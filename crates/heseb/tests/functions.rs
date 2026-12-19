//! The less common functions against values from elsewhere: the exact ones
//! were worked out with forty digits by an independent script, the others
//! stand in the documentation of Excel, rounded as they are there.

use std::sync::Arc;

use heseb::addr::CellRef;
use heseb::formula::ast::{Dialect, Printer};
use heseb::formula::engine::{Engine, Outcome};
use heseb::formula::functions::file_prefix;
use heseb::formula::{ErrKind, Value, parse};

fn run(cells: &[(&str, Value)], formula: &str) -> (Value, bool) {
    let mut eng = Engine::new();
    eng.add_sheet("S");
    for (at, v) in cells {
        eng.set_value(0, CellRef::parse(at).unwrap(), v.clone());
    }
    let at = CellRef::parse("Z100").unwrap();
    let expr = parse(formula).unwrap_or_else(|e| panic!("{formula}: {e:?}"));
    eng.set_formula(0, at, Arc::new(expr), None);
    eng.calculate();
    let known = !matches!(eng.formulas[0].outcome, Outcome::Unknown(_));
    (
        eng.sheets[0].slot(at.row, at.col).unwrap().value.clone(),
        known,
    )
}

fn one(formula: &str) -> Value {
    run(&[], formula).0
}

fn near(formula: &str, want: f64, tolerance: f64) {
    match one(formula) {
        Value::Num(got) => assert!(
            (got - want).abs() <= want.abs() * tolerance,
            "{formula}: got {got}, want {want}"
        ),
        other => panic!("{formula} gave {other:?}"),
    }
}

const EXACT: &[(&str, f64)] = &[
    (r#"GAMMA(2.5)"#, 1.329340388179137),
    (r#"GAMMA(0.1)"#, 9.513507698668732),
    (r#"GAMMA(-3.75)"#, 0.2678661288614166),
    (r#"GAMMALN(4.5)"#, 2.4537365708424423),
    (r#"GAMMALN.PRECISE(100.25)"#, 360.28455963776423),
    (r#"GAMMA.DIST(10.00001131,9,2,TRUE)"#, 0.06809400386978733),
    (r#"GAMMA.DIST(10.00001131,9,2,FALSE)"#, 0.032639130418294),
    (r#"GAMMA.DIST(0.3,0.4,2,TRUE)"#, 0.5060358722459367),
    (r#"GAMMA.DIST(0.3,0.4,2,FALSE)"#, 0.605589444198576),
    (r#"CHISQ.DIST(0.5,1,TRUE)"#, 0.5204998778130465),
    (r#"CHISQ.DIST(2,3,FALSE)"#, 0.20755374871029736),
    (r#"CHISQ.DIST.RT(18.307,10)"#, 0.050000589091398095),
    (r#"CHIDIST(60,10)"#, 3.6243009520614882e-09),
    (r#"BETA.DIST(2,8,10,TRUE,1,3)"#, 0.6854705810546875),
    (r#"BETA.DIST(2,8,10,FALSE,1,3)"#, 1.4837646484375),
    (r#"BETADIST(0.01,0.5,0.7)"#, 0.07989509846265794),
    (r#"BETA.DIST(0.3,0.5,3,FALSE)"#, 0.8387001661797856),
    (r#"BETA.DIST(0.3,3,0.5,FALSE)"#, 0.10084741391258946),
    (r#"BETA.DIST(0.3,0.5,0.5,FALSE)"#, 0.6946091180428566),
    (r#"F.DIST(15.2069,6,4,TRUE)"#, 0.9900000430027627),
    (r#"F.DIST.RT(15.2068649,6,4)"#, 0.009999999952464601),
    (r#"F.DIST(15.2069,6,4,FALSE)"#, 0.0012237917087831731),
    (r#"F.DIST(0.7,1,5,FALSE)"#, 0.3062459002031479),
    (r#"T.DIST.2T(1.959999998,60)"#, 0.054644929975920874),
    (r#"T.DIST(-2.5,7,TRUE)"#, 0.020496109292876447),
    (r#"T.DIST.RT(0.01,3)"#, 0.496324555706426),
    (r#"TDIST(1.96,60,1)"#, 0.027322464868264625),
    (r#"T.DIST(1.2,5,FALSE)"#, 0.1776586134649355),
    (r#"T.DIST(1.2,2000,FALSE)"#, 0.19414221373038487),
    (r#"T.DIST(3,1,TRUE)"#, 0.8975836176504333),
    (r#"BINOM.DIST(6,10,0.5,FALSE)"#, 0.205078125),
    (r#"BINOM.DIST(60,100,0.55,TRUE)"#, 0.865745958945308),
    (r#"BINOM.DIST.RANGE(60,0.75,45,50)"#, 0.5236297934718872),
    (r#"BINOM.DIST.RANGE(60,0.75,48)"#, 0.0839749674290475),
    (r#"HYPGEOM.DIST(1,4,8,20,TRUE)"#, 0.46542827657378744),
    (r#"HYPGEOM.DIST(1,4,8,20,FALSE)"#, 0.3632610939112487),
    (r#"HYPGEOM.DIST(30,50,60,100,TRUE)"#, 0.5807916780398515),
    (r#"NEGBINOM.DIST(10,5,0.25,TRUE)"#, 0.3135140584781766),
    (r#"NEGBINOMDIST(10,5,0.25)"#, 0.05504866037517786),
    (r#"POISSON.DIST(790,800,TRUE)"#, 0.37045873544069224),
    (r#"POISSON.DIST(800,800,FALSE)"#, 0.014103270421583719),
    (r#"ERF(0.745)"#, 0.7079289200957377),
    (r#"ERF(0.1,2.5)"#, 0.8871301319642702),
    (r#"ERFC(3)"#, 2.209049699858544e-05),
    (r#"GAUSS(2)"#, 0.4772498680518208),
    (r#"LOGNORM.DIST(4,3.5,1.2,TRUE)"#, 0.03908355570680047),
    (r#"WEIBULL.DIST(105,20,100,TRUE)"#, 0.9295813900692768),
    (r#"WEIBULL.DIST(105,20,100,FALSE)"#, 0.03558886402450438),
    (r#"T.DIST(T.INV(0.02,7),7,TRUE)"#, 0.02),
    (r#"T.DIST.2T(T.INV.2T(0.05,60),60)"#, 0.05),
    (r#"CHISQ.DIST(CHISQ.INV(0.93,1),1,TRUE)"#, 0.93),
    (r#"CHISQ.DIST.RT(CHISQ.INV.RT(0.05,10),10)"#, 0.05),
    (r#"F.DIST(F.INV(0.01,6,4),6,4,TRUE)"#, 0.01),
    (r#"F.DIST.RT(F.INV.RT(0.01,6,4),6,4)"#, 0.01),
    (
        r#"BETA.DIST(BETA.INV(0.685470581,8,10,1,3),8,10,TRUE,1,3)"#,
        0.685470581,
    ),
    (r#"GAMMA.DIST(GAMMA.INV(0.068094,9,2),9,2,TRUE)"#, 0.068094),
    (
        r#"LOGNORM.DIST(LOGNORM.INV(0.039084,3.5,1.2),3.5,1.2,TRUE)"#,
        0.039084,
    ),
    (
        r#"ROUND(INDEX(LINEST({3.1;4.7;8.2;9.9;14.2;15.1;20.3},{100,10000;101,10201;102,10404;103,10609;104,10816;105,11025;106,11236}),1),9)"#,
        0.121428571,
    ),
    (
        r#"ROUND(INDEX(LINEST({3.1;4.7;8.2;9.9;14.2;15.1;20.3},{100,10000;101,10201;102,10404;103,10609;104,10816;105,11025;106,11236}),2),9)"#,
        -22.214285714,
    ),
    (
        r#"ROUND(INDEX(LINEST({3.1;4.7;8.2;9.9;14.2;15.1;20.3},{100,10000;101,10201;102,10404;103,10609;104,10816;105,11025;106,11236}),3),9)"#,
        1010.135714286,
    ),
    (
        r#"ROUND(INDEX(LINEST({3.1;4.7;8.2;9.9;14.2;15.1;20.3},{100,10000;101,10201;102,10404;103,10609;104,10816;105,11025;106,11236},FALSE,TRUE),5,2),8)"#,
        4.37189384,
    ),
    (
        r#"ROUND(SUM(TREND({3.1;4.7;8.2;9.9;14.2;15.1;20.3},{100,10000;101,10201;102,10404;103,10609;104,10816;105,11025;106,11236},{110,12100},FALSE)),8)"#,
        31.5842371,
    ),
    (r#"ROUND(IMREAL(IMSIN("4+3i")),10)"#, -7.6192317203),
    (r#"ROUND(IMAGINARY(IMSIN("4+3i")),10)"#, -6.5481200409),
    (r#"ROUND(IMREAL(IMCOS("4+3i")),10)"#, -6.5806630406),
    (r#"ROUND(IMAGINARY(IMCOS("4+3i")),10)"#, 7.5815527427),
    (r#"ROUND(IMREAL(IMTAN("4+3i")),10)"#, 0.0049082581),
    (r#"ROUND(IMAGINARY(IMTAN("4+3i")),10)"#, 1.0007095361),
    (r#"ROUND(IMREAL(IMCOT("4+3i")),10)"#, 0.0049011824),
    (r#"ROUND(IMAGINARY(IMCOT("4+3i")),10)"#, -0.9992669278),
    (r#"ROUND(IMREAL(IMSEC("4+3i")),10)"#, -0.0652940279),
    (r#"ROUND(IMAGINARY(IMSEC("4+3i")),10)"#, -0.0752249603),
    (r#"ROUND(IMREAL(IMCSC("4+3i")),10)"#, -0.0754898329),
    (r#"ROUND(IMAGINARY(IMCSC("4+3i")),10)"#, 0.0648774714),
    (r#"ROUND(IMREAL(IMSINH("4+3i")),10)"#, -27.016813258),
    (r#"ROUND(IMAGINARY(IMSINH("4+3i")),10)"#, 3.8537380379),
    (r#"ROUND(IMREAL(IMCOSH("4+3i")),10)"#, -27.0349456031),
    (r#"ROUND(IMAGINARY(IMCOSH("4+3i")),10)"#, 3.8511533348),
    (r#"ROUND(IMREAL(IMSECH("4+3i")),10)"#, -0.0362534969),
    (r#"ROUND(IMAGINARY(IMSECH("4+3i")),10)"#, -0.0051643446),
    (r#"ROUND(IMREAL(IMCSCH("4+3i")),10)"#, -0.0362758896),
    (r#"ROUND(IMAGINARY(IMCSCH("4+3i")),10)"#, -0.0051744732),
    (r#"ROUND(IMREAL(IMLN("4+3i")),10)"#, 1.6094379124),
    (r#"ROUND(IMAGINARY(IMLN("4+3i")),10)"#, 0.6435011088),
    (r#"ROUND(IMREAL(IMLOG10("4+3i")),10)"#, 0.6989700043),
    (r#"ROUND(IMAGINARY(IMLOG10("4+3i")),10)"#, 0.2794689806),
    (r#"ROUND(IMREAL(IMLOG2("4+3i")),10)"#, 2.3219280949),
    (r#"ROUND(IMAGINARY(IMLOG2("4+3i")),10)"#, 0.9283758585),
    (r#"ROUND(IMREAL(IMEXP("4+3i")),10)"#, -54.0517588611),
    (r#"ROUND(IMAGINARY(IMEXP("4+3i")),10)"#, 7.7048913727),
    (r#"ROUND(IMREAL(IMPOWER("4+3i",2.5)),8)"#, -2.12132034),
    (r#"IMARGUMENT("4+3i")"#, 0.6435011087932844),
];

const DOCUMENTED: &[(&str, f64)] = &[
    (r#"T.INV.2T(0.546449,60)"#, 0.606533),
    (r#"BETA.INV(0.685470581,8,10,1,3)"#, 2.0),
    (r#"F.INV.RT(0.01,6,4)"#, 15.20686),
    (r#"CHISQ.INV.RT(0.050001,10)"#, 18.306973),
    (r#"GAMMA.INV(0.068094,9,2)"#, 10.0000112),
    (r#"CONFIDENCE.T(0.05,1,50)"#, 0.284196855),
    (r#"BINOM.INV(6,0.5,0.75)"#, 4.0),
    (
        r#"CHISQ.TEST({58,35;11,25;10,23},{45.35,47.65;17.56,18.44;16.09,16.91})"#,
        0.0003082,
    ),
    (r#"F.TEST({6,7,9,15,21},{20,28,31,38,40})"#, 0.64831785),
    (
        r#"T.TEST({3,4,5,8,9,1,2,4,5},{6,19,3,2,14,4,5,17,1},2,1)"#,
        0.196016,
    ),
    (r#"Z.TEST({3,6,7,8,6,5,4,2,1,9},4)"#, 0.090574),
    (r#"Z.TEST({3,6,7,8,6,5,4,2,1,9},6)"#, 0.863043),
    (r#"PROB({0,1,2,3},{0.2,0.3,0.1,0.4},2)"#, 0.1),
    (r#"PROB({0,1,2,3},{0.2,0.3,0.1,0.4},1,3)"#, 0.8),
    (r#"SKEW.P(3,4,5,2,3,4,5,6,4,7)"#, 0.303193),
    (r#"VDB(2400,300,3650,0,1)"#, 1.3150685),
    (r#"VDB(2400,300,120,0,1)"#, 40.0),
    (r#"VDB(2400,300,10,0,1)"#, 480.0),
    (r#"VDB(2400,300,120,6,18)"#, 396.3060533),
    (r#"VDB(2400,300,120,6,18,1.5)"#, 311.8089367),
    (r#"VDB(2400,300,10,0,0.875,1.5)"#, 315.0),
    (r#"ACCRINT(39508,39691,39569,0.1,1000,2,0)"#, 16.666667),
    (
        r#"ACCRINT(DATE(2008,3,5),39691,39569,0.1,1000,2,0,FALSE)"#,
        15.555556,
    ),
    (
        r#"ACCRINT(DATE(2008,4,5),39691,39569,0.1,1000,2,0,TRUE)"#,
        7.2222222,
    ),
    (r#"ACCRINTM(39539,39614,0.1,1000,3)"#, 20.54794521),
    (r#"AMORDEGRC(2400,39679,39813,300,1,0.15,1)"#, 776.0),
    (r#"AMORLINC(2400,39679,39813,300,1,0.15,1)"#, 360.0),
    (r#"COUPDAYBS(DATE(2011,1,25),DATE(2011,11,15),2,1)"#, 71.0),
    (r#"COUPDAYS(DATE(2011,1,25),DATE(2011,11,15),2,1)"#, 181.0),
    (r#"COUPDAYSNC(DATE(2011,1,25),DATE(2011,11,15),2,1)"#, 110.0),
    (r#"COUPNCD(DATE(2011,1,25),DATE(2011,11,15),2,1)"#, 40678.0),
    (r#"COUPPCD(DATE(2011,1,25),DATE(2011,11,15),2,1)"#, 40497.0),
    (r#"COUPNUM(DATE(2007,1,25),DATE(2008,11,15),2,1)"#, 4.0),
    (
        r#"DISC(DATE(2018,7,1),DATE(2048,1,1),97.975,100,1)"#,
        0.000686384,
    ),
    (r#"DURATION(43282,54058,0.08,0.09,2,1)"#, 10.9191453),
    (
        r#"MDURATION(DATE(2008,1,1),DATE(2016,1,1),0.08,0.09,2,1)"#,
        5.73567,
    ),
    (r#"INTRATE(39493,39583,1000000,1014420,2)"#, 0.05768),
    (
        r#"PRICE(DATE(2008,2,15),DATE(2017,11,15),0.0575,0.065,100,2,0)"#,
        94.63436,
    ),
    (
        r#"PRICEDISC(DATE(2008,2,16),DATE(2008,3,1),0.0525,100,2)"#,
        99.79583,
    ),
    (
        r#"PRICEMAT(DATE(2008,2,15),DATE(2008,4,13),DATE(2007,11,11),0.061,0.061,0)"#,
        99.98449888,
    ),
    (
        r#"RECEIVED(DATE(2008,2,15),DATE(2008,5,15),1000000,0.0575,2)"#,
        1014584.654,
    ),
    (
        r#"TBILLEQ(DATE(2008,3,31),DATE(2008,6,1),0.0914)"#,
        0.09415149,
    ),
    (r#"TBILLPRICE(DATE(2008,3,31),DATE(2008,6,1),0.09)"#, 98.45),
    (
        r#"TBILLYIELD(DATE(2008,3,31),DATE(2008,6,1),98.45)"#,
        0.0914169629,
    ),
    (
        r#"YIELD(DATE(2008,2,15),DATE(2016,11,15),0.0575,95.04287,100,2,0)"#,
        0.065,
    ),
    (
        r#"YIELDDISC(DATE(2008,2,16),DATE(2008,3,1),99.795,100,2)"#,
        0.052823,
    ),
    (
        r#"YIELDMAT(DATE(2008,3,15),DATE(2008,11,3),DATE(2007,11,8),0.0625,100.0123,0)"#,
        0.060954,
    ),
    (
        r#"ODDFPRICE(DATE(2008,11,11),DATE(2021,3,1),DATE(2008,10,15),DATE(2009,3,1),0.0785,0.0625,100,2,1)"#,
        113.597717,
    ),
    (
        r#"ODDFYIELD(DATE(2008,11,11),DATE(2021,3,1),DATE(2008,10,15),DATE(2009,3,1),0.0575,84.5,100,2,0)"#,
        0.077245542,
    ),
    (
        r#"ODDLPRICE(DATE(2008,2,7),DATE(2008,6,15),DATE(2007,10,15),0.0375,0.0405,100,2,0)"#,
        99.87828601,
    ),
    (
        r#"ODDLYIELD(DATE(2008,4,20),DATE(2008,6,15),DATE(2007,12,24),0.0375,99.875,100,2,0)"#,
        0.0451922,
    ),
    (r#"CONVERT(1,"lbm","kg")"#, 0.45359237),
    (r#"CONVERT(68,"F","C")"#, 20.0),
    (r#"CONVERT(100,"ft2","m^2")"#, 9.290304),
    (r#"CONVERT(1,"kibit","bit")"#, 1024.0),
    (r#"CONVERT(5,"cm2","mm2")"#, 500.0),
    (r#"CONVERT(1,"mi","km")"#, 1.609344),
    (r#"CONVERT(300,"mK","K")"#, 0.3),
    (r#"CONVERT(60,"mph","m/s")"#, 26.8224),
    (r#"HEX2DEC("FFFFFFFF5B")"#, -165.0),
    (r#"HEX2DEC("3DA408B9")"#, 1034160313.0),
    (r#"BIN2DEC(1111111111)"#, -1.0),
    (r#"BITLSHIFT(4,2)"#, 16.0),
    (r#"BITRSHIFT(13,2)"#, 3.0),
    (r#"BITLSHIFT(13,-2)"#, 3.0),
    (r#"IMABS("5+12i")"#, 13.0),
    (r#"PERCENTOF({1,2},{1,2,3,4})"#, 0.3),
    (r#"LAMBDA(x,x+1)(5)"#, 6.0),
    (r#"LAMBDA(x,[y],IF(ISOMITTED(y),x,x+y))(5)"#, 5.0),
    (r#"LAMBDA(x,[y],IF(ISOMITTED(y),x,x+y))(5,2)"#, 7.0),
    (r#"LAMBDA(x,[y],IF(ISOMITTED(y),x,x+y))(5,)"#, 5.0),
    (r#"LAMBDA(x,LAMBDA(y,x*y))(3)(4)"#, 12.0),
    (r#"SUM(BYROW({1,2;3,4},MAX))"#, 6.0),
    (r#"REDUCE(2,{3,4},PRODUCT)"#, 24.0),
    (r#"INDEX(LINEST({1,9,5,7},{0,4,2,3}),1)"#, 2.0),
    (r#"INDEX(LINEST({1,9,5,7},{0,4,2,3}),2)"#, 1.0),
    (
        r#"INDEX(GROWTH({33100,47300,69000,102000,150000,220000},{11,12,13,14,15,16},17),1)"#,
        320196.7184,
    ),
    (
        r#"INDEX(LOGEST({33100,47300,69000,102000,150000,220000},{11,12,13,14,15,16}),1)"#,
        1.4633,
    ),
    (
        r#"INDEX(LOGEST({33100,47300,69000,102000,150000,220000},{11,12,13,14,15,16}),2)"#,
        495.3048,
    ),
    (
        r#"INDEX(LINEST({142000;144000;151000;150000;139000;169000;126000;142900;163000;169000;149000},{2310,2,2,20;2333,2,2,12;2356,3,1.5,33;2379,3,2,43;2402,2,3,53;2425,4,2,23;2448,2,1.5,99;2471,2,2,34;2494,3,3,23;2517,4,4,55;2540,2,3,22},TRUE,TRUE),1,1)"#,
        -234.2371645,
    ),
    (
        r#"INDEX(LINEST({142000;144000;151000;150000;139000;169000;126000;142900;163000;169000;149000},{2310,2,2,20;2333,2,2,12;2356,3,1.5,33;2379,3,2,43;2402,2,3,53;2425,4,2,23;2448,2,1.5,99;2471,2,2,34;2494,3,3,23;2517,4,4,55;2540,2,3,22},TRUE,TRUE),1,2)"#,
        2553.21066,
    ),
    (
        r#"INDEX(LINEST({142000;144000;151000;150000;139000;169000;126000;142900;163000;169000;149000},{2310,2,2,20;2333,2,2,12;2356,3,1.5,33;2379,3,2,43;2402,2,3,53;2425,4,2,23;2448,2,1.5,99;2471,2,2,34;2494,3,3,23;2517,4,4,55;2540,2,3,22},TRUE,TRUE),1,3)"#,
        12529.76817,
    ),
    (
        r#"INDEX(LINEST({142000;144000;151000;150000;139000;169000;126000;142900;163000;169000;149000},{2310,2,2,20;2333,2,2,12;2356,3,1.5,33;2379,3,2,43;2402,2,3,53;2425,4,2,23;2448,2,1.5,99;2471,2,2,34;2494,3,3,23;2517,4,4,55;2540,2,3,22},TRUE,TRUE),1,4)"#,
        27.64138737,
    ),
    (
        r#"INDEX(LINEST({142000;144000;151000;150000;139000;169000;126000;142900;163000;169000;149000},{2310,2,2,20;2333,2,2,12;2356,3,1.5,33;2379,3,2,43;2402,2,3,53;2425,4,2,23;2448,2,1.5,99;2471,2,2,34;2494,3,3,23;2517,4,4,55;2540,2,3,22},TRUE,TRUE),1,5)"#,
        52317.83051,
    ),
    (
        r#"INDEX(LINEST({142000;144000;151000;150000;139000;169000;126000;142900;163000;169000;149000},{2310,2,2,20;2333,2,2,12;2356,3,1.5,33;2379,3,2,43;2402,2,3,53;2425,4,2,23;2448,2,1.5,99;2471,2,2,34;2494,3,3,23;2517,4,4,55;2540,2,3,22},TRUE,TRUE),2,1)"#,
        13.26801148,
    ),
    (
        r#"INDEX(LINEST({142000;144000;151000;150000;139000;169000;126000;142900;163000;169000;149000},{2310,2,2,20;2333,2,2,12;2356,3,1.5,33;2379,3,2,43;2402,2,3,53;2425,4,2,23;2448,2,1.5,99;2471,2,2,34;2494,3,3,23;2517,4,4,55;2540,2,3,22},TRUE,TRUE),2,2)"#,
        530.6691519,
    ),
    (
        r#"INDEX(LINEST({142000;144000;151000;150000;139000;169000;126000;142900;163000;169000;149000},{2310,2,2,20;2333,2,2,12;2356,3,1.5,33;2379,3,2,43;2402,2,3,53;2425,4,2,23;2448,2,1.5,99;2471,2,2,34;2494,3,3,23;2517,4,4,55;2540,2,3,22},TRUE,TRUE),2,3)"#,
        400.0668382,
    ),
    (
        r#"INDEX(LINEST({142000;144000;151000;150000;139000;169000;126000;142900;163000;169000;149000},{2310,2,2,20;2333,2,2,12;2356,3,1.5,33;2379,3,2,43;2402,2,3,53;2425,4,2,23;2448,2,1.5,99;2471,2,2,34;2494,3,3,23;2517,4,4,55;2540,2,3,22},TRUE,TRUE),2,4)"#,
        5.429374042,
    ),
    (
        r#"INDEX(LINEST({142000;144000;151000;150000;139000;169000;126000;142900;163000;169000;149000},{2310,2,2,20;2333,2,2,12;2356,3,1.5,33;2379,3,2,43;2402,2,3,53;2425,4,2,23;2448,2,1.5,99;2471,2,2,34;2494,3,3,23;2517,4,4,55;2540,2,3,22},TRUE,TRUE),2,5)"#,
        12237.3616,
    ),
    (
        r#"INDEX(LINEST({142000;144000;151000;150000;139000;169000;126000;142900;163000;169000;149000},{2310,2,2,20;2333,2,2,12;2356,3,1.5,33;2379,3,2,43;2402,2,3,53;2425,4,2,23;2448,2,1.5,99;2471,2,2,34;2494,3,3,23;2517,4,4,55;2540,2,3,22},TRUE,TRUE),3,1)"#,
        0.996747993,
    ),
    (
        r#"INDEX(LINEST({142000;144000;151000;150000;139000;169000;126000;142900;163000;169000;149000},{2310,2,2,20;2333,2,2,12;2356,3,1.5,33;2379,3,2,43;2402,2,3,53;2425,4,2,23;2448,2,1.5,99;2471,2,2,34;2494,3,3,23;2517,4,4,55;2540,2,3,22},TRUE,TRUE),3,2)"#,
        970.5784629,
    ),
    (
        r#"INDEX(LINEST({142000;144000;151000;150000;139000;169000;126000;142900;163000;169000;149000},{2310,2,2,20;2333,2,2,12;2356,3,1.5,33;2379,3,2,43;2402,2,3,53;2425,4,2,23;2448,2,1.5,99;2471,2,2,34;2494,3,3,23;2517,4,4,55;2540,2,3,22},TRUE,TRUE),4,1)"#,
        459.7536742,
    ),
    (
        r#"INDEX(LINEST({142000;144000;151000;150000;139000;169000;126000;142900;163000;169000;149000},{2310,2,2,20;2333,2,2,12;2356,3,1.5,33;2379,3,2,43;2402,2,3,53;2425,4,2,23;2448,2,1.5,99;2471,2,2,34;2494,3,3,23;2517,4,4,55;2540,2,3,22},TRUE,TRUE),4,2)"#,
        6.0,
    ),
    (
        r#"INDEX(LINEST({142000;144000;151000;150000;139000;169000;126000;142900;163000;169000;149000},{2310,2,2,20;2333,2,2,12;2356,3,1.5,33;2379,3,2,43;2402,2,3,53;2425,4,2,23;2448,2,1.5,99;2471,2,2,34;2494,3,3,23;2517,4,4,55;2540,2,3,22},TRUE,TRUE),5,1)"#,
        1732393319.0,
    ),
    (
        r#"INDEX(LINEST({142000;144000;151000;150000;139000;169000;126000;142900;163000;169000;149000},{2310,2,2,20;2333,2,2,12;2356,3,1.5,33;2379,3,2,43;2402,2,3,53;2425,4,2,23;2448,2,1.5,99;2471,2,2,34;2494,3,3,23;2517,4,4,55;2540,2,3,22},TRUE,TRUE),5,2)"#,
        5652135.316,
    ),
];

const TEXTS: &[(&str, &str)] = &[
    (r#"DEC2HEX(100,4)"#, r#"0064"#),
    (r#"DEC2HEX(-54)"#, r#"FFFFFFFFCA"#),
    (r#"DEC2BIN(9,4)"#, r#"1001"#),
    (r#"DEC2BIN(-100)"#, r#"1110011100"#),
    (r#"OCT2BIN("7777777000")"#, r#"1000000000"#),
    (r#"HEX2BIN("F",8)"#, r#"00001111"#),
    (r#"BIN2HEX("11111011",4)"#, r#"00FB"#),
    (r#"OCT2HEX(100,4)"#, r#"0040"#),
    (r#"DEC2OCT(-100)"#, r#"7777777634"#),
    (r#"COMPLEX(3,4)"#, r#"3+4i"#),
    (r#"COMPLEX(0,1,"j")"#, r#"j"#),
    (r#"COMPLEX(1,0)"#, r#"1"#),
    (r#"COMPLEX(0,-1)"#, r#"-i"#),
    (r#"IMSUM("3+4i","5-3i")"#, r#"8+i"#),
    (r#"IMPRODUCT("3+4i","5-3i")"#, r#"27+11i"#),
    (r#"IMPRODUCT("1+2i",30)"#, r#"30+60i"#),
    (r#"IMSUB("13+4i","5+3i")"#, r#"8+i"#),
    (r#"IMDIV("-238+240i","10+24i")"#, r#"5+12i"#),
    (r#"IMSQRT("1+i")"#, r#"1.09868411346781+0.455089860562227i"#),
    (r#"IMCONJUGATE("3+4i")"#, r#"3-4i"#),
    (r#"ARRAYTOTEXT({1,2;"a",TRUE})"#, r#"1, 2, a, TRUE"#),
    (r#"ARRAYTOTEXT({1,2;"a",TRUE},1)"#, r#"{1,2;"a",TRUE}"#),
    (r#"ENCODEURL("a b/ä")"#, r#"a%20b%2F%C3%A4"#),
];

#[test]
fn exact_values() {
    for (f, want) in EXACT {
        near(f, *want, 1e-12);
    }
}

/// Excel's own numbers, which it gives to fewer right digits than it could.
#[test]
fn bessel_functions_as_excel_has_them() {
    // Known from Excel to the last digit.
    near("BESSELI(1.5,1)", 0.981_666_428_475_166_05, 1e-16);
    near("BESSELJ(1.9,2)", 0.329_925_828_669_785, 1e-15);
    // From its documentation.
    near("BESSELK(1.5,1)", 0.277_387_804, 2e-9);
    near("BESSELY(2.5,1)", 0.145_918_138, 4e-9);
    // The others are near the exact ones.
    for (f, want) in [
        (r#"BESSELJ(1.9,0)"#, 0.2818185593743855),
        (r#"BESSELJ(1.9,2)"#, 0.32992572769238726),
        (r#"BESSELJ(12.5,5)"#, 0.03473769976223973),
        (r#"BESSELJ(3,20)"#, 1.2275946737992987e-15),
        (r#"BESSELI(1.5,1)"#, 0.9816664285779075),
        (r#"BESSELI(7,0)"#, 168.5939085102897),
        (r#"BESSELI(7,4)"#, 51.00375039643626),
        (r#"BESSELY(2.5,0)"#, 0.4980703596152319),
        (r#"BESSELY(2.5,1)"#, 0.1459181379667858),
        (r#"BESSELY(2.5,3)"#, -0.756055496753671),
        (r#"BESSELY(0.01,1)"#, -63.67859628206066),
        (r#"BESSELK(1.5,0)"#, 0.21380556264752573),
        (r#"BESSELK(1.5,1)"#, 0.2773878004568438),
        (r#"BESSELK(1.5,2)"#, 0.5836559632566508),
        (r#"BESSELK(0.001,0)"#, 7.023688800562382),
        (r#"BESSELI(1.5,1)"#, 0.981666428),
    ] {
        near(f, want, 4e-7);
    }
}

#[test]
fn documented_values() {
    for (f, want) in DOCUMENTED {
        near(f, *want, 3e-5);
    }
    for (f, want) in TEXTS {
        assert_eq!(one(f), Value::text(want), "{f}");
    }
}

#[test]
fn errors_of_the_less_common_functions() {
    use ErrKind::{Calc, Div0, NA, Num, Ref, Value as Val};
    for (f, want) in [
        ("GAMMA(0)", Num),
        ("GAMMA(-2)", Num),
        ("GAMMA(172)", Num),
        ("GAMMALN(0)", Num),
        ("CHISQ.DIST(-1,3,TRUE)", Num),
        ("CHISQ.DIST(1,0.5,TRUE)", Num),
        ("CHISQ.INV(1,3)", Num),
        ("CHISQ.INV.RT(0,3)", Num),
        ("F.DIST(1,0,3,TRUE)", Num),
        ("T.INV(0,3)", Num),
        ("T.DIST.2T(-1,3)", Num),
        ("BETA.DIST(2,1,1,TRUE)", Num),
        ("GAMMA.DIST(0,0.5,1,FALSE)", Num),
        ("CONFIDENCE.T(0.05,1,1)", Div0),
        ("HYPGEOM.DIST(5,4,8,20,TRUE)", Num),
        ("CHISQ.TEST({1,2},{1,2,3})", NA),
        ("CHISQ.TEST({1,2},{1,0})", Div0),
        ("F.TEST({1},{1,2})", Div0),
        ("T.TEST({1,2},{1,2,3},2,1)", NA),
        ("T.TEST({1,2},{1,2,3},3,2)", Num),
        ("PROB({1,2},{0.5,0.6},1)", Num),
        ("DEC2BIN(512)", Num),
        ("DEC2BIN(9,3)", Num),
        ("BIN2DEC(12)", Num),
        ("BIN2DEC(11111111111)", Num),
        ("HEX2BIN(\"200\")", Num),
        ("DEC2HEX(TRUE)", Val),
        ("BITLSHIFT(1,48)", Num),
        ("BITLSHIFT(1,54)", Num),
        ("COMPLEX(1,2,\"k\")", Val),
        ("IMSUM(\"1+i\",\"1+j\")", Val),
        ("IMABS(\"1+x\")", Num),
        ("IMDIV(\"1\",0)", Num),
        ("IMARGUMENT(0)", Div0),
        ("IMLN(0)", Num),
        ("BESSELK(0,1)", Num),
        ("BESSELJ(1,-1)", Num),
        ("CONVERT(1,\"m\",\"kg\")", NA),
        ("CONVERT(1,\"kft\",\"m\")", NA),
        ("PRICE(200,100,0.1,0.1,100,2)", Num),
        ("PRICE(100,200,0.1,0.1,100,3)", Num),
        ("COUPNUM(100,200,2,5)", Num),
        ("VDB(100,10,5,0,6)", Num),
        ("LINEST({1;2;3},{1;2})", Ref),
        ("LINEST({1;2;3},{1;2;\"a\"})", Val),
        ("LOGEST({1,0,3})", Num),
        ("ARRAYTOTEXT({1,2},2)", Val),
        ("LAMBDA(x,y,x+y)(1)", Val),
        ("LAMBDA(x,x)(1,2)", Val),
        ("BYROW({1,2},DEC2BIN)", Calc),
        ("DDB(1E+300,0,1E+300,1E+300,-1)", Num),
    ] {
        assert_eq!(one(f), Value::Err(want), "{f}");
    }
}

#[test]
fn what_is_not_certain_is_said() {
    for f in [
        "CONVERT(1,\"u\",\"g\")",
        "CONVERT(1,\"keV\",\"J\")",
        "VDB(2400,300,10,0.5,1.5)",
        "LINEST({1;2;3;4},{1,2;2,4;3,6;4,8})",
        "REGEXTEST(\"é\",\"\\w\")",
        "REGEXTEST(\"a\",\"(\")",
        "REGEXEXTRACT(\"a\",\"a\",2)",
        "REGEXREPLACE(\"a\",\"a\",\"b\",2)",
        "REGEXREPLACE(\"aab\",\"a*\",\"-\")",
        "REGEXREPLACE(\"a\",\"a\",\"$1\")",
        "XMATCH(\"a\",{\"A\"},3)",
        "ODDFPRICE(39763,44256,39736,39880,0.0785,0.0625,100,2,1)",
        // Whole periods of other lengths than the basis says, first coupons on
        // the last of February, and yields below 0.
        "ODDFPRICE(DATE(2008,11,11),DATE(2021,3,1),DATE(2008,3,15),DATE(2009,3,1),0.0785,0.0625,100,2,2)",
        "ODDFPRICE(DATE(2008,11,11),DATE(2021,8,28),DATE(2008,10,15),DATE(2009,2,28),0.0785,0.0625,100,2,0)",
        "ODDFYIELD(DATE(2008,11,11),DATE(2021,3,1),DATE(2008,10,15),DATE(2009,3,1),0.01,200,100,2,0)",
        "ODDLPRICE(DATE(2008,5,7),DATE(2008,6,15),DATE(2007,10,15),0.0375,0.0405,100,2,3)",
        // Regular expressions
        "REGEXTEST(\"1\",\"[:digit:]\")",
        // Groups
        "GROUPBY({1;2},{3;4},LAMBDA(x,VSTACK(x,x)))",
        "GROUPBY({1;2},{3;4},SUM,,,,,7)",
        "PIVOTBY({1;2},{1;2},{3;4},SUM,,,,,,,9)",
        "REGEXREPLACE(\"ab\",\"[a-z]\",\"\\U$0\")",
        "REGEXEXTRACT(\"a\",\"b*\")",
        "REGEXREPLACE(\"ß\",\".\",\"\\U$0\")",
        "GROUPBY(A1:A3,B1:B3,SUM)",
        "GROUPBY({\"a\";\"A\"},{1;2},SUM)",
        "GROUPBY({\"a\";\"b\"},{1;1},SUM,,,2)",
        "GROUPBY({\"a\",1,1;\"b\",2,1},{1;1},SUM,,2)",
        "GROUPBY({\"a\",1;\"a\",2},{1;2},SUM,,-2,3)",
        "GROUPBY({\"a\",1;\"a\",2},{1;2},SUM,,1,3)",
        "GROUPBY({\"a\",1;\"a\",2},{1;2},SUM,,,3)",
        "GROUPBY({\"a\";\"b\"},{1;2},VSTACK(SUM,MAX))",
        "GROUPBY({\"a\";\"b\"},{1;2},HSTACK(SUM,LAMBDA(x,1)))",
        "GROUPBY({\"a\";\"b\"},{1,2;2,3},HSTACK(SUM,MAX))",
        "GROUPBY({1;2},{\"a\";\"b\"},ARRAYTOTEXT)",
        "PIVOTBY({\"a\";\"b\"},{1;2},{1,3;2,4},SUM)",
        "PIVOTBY({\"a\";\"b\"},{1;2},{1;2},HSTACK(SUM,MAX))",
        "PIVOTBY({\"a\";\"b\"},{1;2},{1;2},SUM,,,2,0)",
        "PIVOTBY({\"a\";\"b\"},{1;2},{1;2},PERCENTOF,,,2)",
        "PIVOTBY({\"a\";\"b\"},{1;2},{1;2},PERCENTOF,,,,,,,4)",
        "PIVOTBY(,,{1;2},SUM)",
        "BESSELJ(1E+300,2)",
        "UPPER(\"straße\")",
        "CHISQ.INV(0.5,10000000000)",
    ] {
        assert!(!run(&[], f).1, "{f}");
    }
}

#[test]
fn one_short_line_is_not_filled_up() {
    for f in [
        "COLUMNS(WRAPROWS({1,2,3},1E+10))",
        "ROWS(WRAPCOLS({1,2,3},5))",
    ] {
        assert_eq!(one(f), Value::Num(3.0), "{f}");
    }
}

/// Nothing here may take long, overflow the stack or panic.
#[test]
fn extreme_arguments() {
    let edge = [
        "0",
        "-1",
        "1",
        "0.5",
        "1E-300",
        "1E+300",
        "-1E+300",
        "1E+10",
        "1E+6",
        "2958465",
        "171",
        "\"a\"",
        "\"-i\"",
        "A1",
        "{1,2;3,4}",
    ];
    let start = std::time::Instant::now();
    for name in heseb::formula::functions::names() {
        let def = heseb::formula::functions::lookup(name).unwrap();
        if def.min == 0 && def.max == 255 {
            continue;
        }
        for n in usize::from(def.min)..=usize::from(def.max).min(usize::from(def.min) + 3) {
            for shift in 0..edge.len() {
                for step in [0, 1, 4] {
                    let args: Vec<&str> = (0..n)
                        .map(|i| edge[(shift + i * step) % edge.len()])
                        .collect();
                    let f = format!("{name}({})", args.join(","));
                    let one = std::time::Instant::now();
                    run(&[], &f);
                    assert!(one.elapsed().as_secs() < 5, "{f}: {:?}", one.elapsed());
                }
            }
        }
    }
    assert!(start.elapsed().as_secs() < 240, "{:?}", start.elapsed());
}

#[test]
fn database_functions() {
    let t = |s: &str| Value::text(s);
    let n = Value::Num;
    let rows = [
        ("Apple", 18.0, 20.0, 14.0, 105.0),
        ("Pear", 12.0, 12.0, 10.0, 96.0),
        ("Cherry", 13.0, 14.0, 9.0, 105.0),
        ("Apple", 14.0, 15.0, 10.0, 75.0),
        ("Pear", 9.0, 8.0, 8.0, 77.0),
        ("Apple", 8.0, 9.0, 6.0, 45.0),
    ];
    let mut cells: Vec<(String, Value)> = Vec::new();
    for (c, name) in ["Tree", "Height", "Age", "Yield", "Profit"]
        .iter()
        .enumerate()
    {
        cells.push((format!("{}4", (b'A' + c as u8) as char), t(name)));
    }
    for (i, r) in rows.iter().enumerate() {
        let row = 5 + i;
        cells.push((format!("A{row}"), t(r.0)));
        for (c, v) in [('B', r.1), ('C', r.2), ('D', r.3), ('E', r.4)] {
            cells.push((format!("{c}{row}"), n(v)));
        }
    }
    for (at, v) in [
        ("A1", t("tree")),
        ("B1", t("Height")),
        ("C1", t("Height")),
        ("A2", t("=Apple")),
        ("B2", t(">10")),
        ("C2", t("<16")),
        ("A3", t("Pea")),
        ("G1", t("Age")),
        ("G2", t(">100")),
        ("H1", t("Nothing")),
        ("H2", n(1.0)),
    ] {
        cells.push((at.into(), v));
    }
    let cells: Vec<(&str, Value)> = cells.iter().map(|(a, v)| (a.as_str(), v.clone())).collect();
    let get = |f: &str| run(&cells, f).0;
    for (f, want) in [
        ("DCOUNT(A4:E10,\"Age\",A1:C2)", 1.0),
        ("DCOUNTA(A4:E10,\"Profit\",A1:C2)", 1.0),
        ("DCOUNT(A4:E10,,A1:A2)", 3.0),
        ("DMAX(A4:E10,\"Profit\",A1:A3)", 105.0),
        ("DMIN(A4:E10,\"Profit\",A1:B2)", 75.0),
        ("DSUM(A4:E10,\"Profit\",A1:A2)", 225.0),
        ("DSUM(A4:E10,5,A1:C3)", 248.0),
        ("DPRODUCT(A4:E10,\"Yield\",A1:C2)", 10.0),
        ("DPRODUCT(A4:E10,\"Yield\",G1:G2)", 0.0),
        ("DAVERAGE(A4:E10,3,A1:B3)", 13.75),
        ("DGET(A4:E10,\"Yield\",A1:C2)", 10.0),
    ] {
        assert_eq!(get(f), n(want), "{f}");
    }
    let Value::Num(sd) = get("DSTDEV(A4:E10,\"Yield\",A1:A3)") else {
        panic!()
    };
    assert!((sd - 2.966_479_394_838_265).abs() < 1e-12);
    let Value::Num(v) = get("DVARP(A4:E10,\"Yield\",A1:A3)") else {
        panic!()
    };
    assert!((v - 7.04).abs() < 1e-12);
    assert_eq!(
        get("DGET(A4:E10,\"Yield\",A1:A2)"),
        Value::Err(ErrKind::Num)
    );
    assert_eq!(
        get("DGET(A4:E10,\"Yield\",G1:G2)"),
        Value::Err(ErrKind::Value)
    );
    assert_eq!(
        get("DAVERAGE(A4:E10,\"Yield\",G1:G2)"),
        Value::Err(ErrKind::Div0)
    );
    assert_eq!(
        get("DSUM(A4:E10,\"Nope\",A1:A2)"),
        Value::Err(ErrKind::Value)
    );
    assert!(!run(&cells, "DSUM(A4:E10,\"Yield\",H1:H2)").1);
    assert_eq!(get("ROWS(TRIMRANGE(A1:Q50))"), n(10.0));
    assert_eq!(get("COLUMNS(TRIMRANGE(A1:Q50,3,1))"), n(17.0));
}

#[test]
fn lambdas_in_the_form_of_a_file() {
    for (shown, stored) in [
        ("LAMBDA(x,x+1)(5)", "_xlfn.LAMBDA(_xlpm.x,_xlpm.x+1)(5)"),
        (
            "LAMBDA(x,[y],IF(ISOMITTED(y),x,x+y))(5,)",
            "_xlfn.LAMBDA(_xlpm.x,_xlop.y,IF(_xlfn.ISOMITTED(_xlpm.y),_xlpm.x,_xlpm.x+_xlpm.y))(5,)",
        ),
        ("BYROW(A1:B2,SUM)", "_xlfn.BYROW(A1:B2,_xleta.SUM)"),
        (
            "GROUPBY(A1:A3,B1:B3,HSTACK(SUM,MAX))",
            "_xlfn.GROUPBY(A1:A3,B1:B3,_xlfn.HSTACK(_xleta.SUM,_xleta.MAX))",
        ),
        (
            "LET(sum,LAMBDA(v,v*10),MAP(A1:A2,sum))",
            "_xlfn.LET(_xlpm.sum,_xlfn.LAMBDA(_xlpm.v,_xlpm.v*10),_xlfn.MAP(A1:A2,_xlpm.sum))",
        ),
    ] {
        let e = parse(shown).unwrap();
        let file = Printer {
            dialect: Dialect::File,
            this_table: None,
            prefix: &file_prefix,
        }
        .print(&e);
        assert_eq!(file, stored);
        assert_eq!(parse(&file).unwrap(), e, "{file}");
        assert_eq!(e.clone(), e);
    }
    // Calls in a row have an end, and what is no function is not called.
    assert!(parse(&format!("LAMBDA(x,x){}", "(1)".repeat(65))).is_err());
    assert!(parse("SUM(A1)(5)").is_err());
}

#[test]
fn functions_with_names() {
    let file = |src: &str| {
        Printer {
            dialect: Dialect::File,
            this_table: None,
            prefix: &file_prefix,
        }
        .print(&parse(src).unwrap())
    };
    // A call of what LET or LAMBDA named carries their mark in a file.
    for (shown, stored) in [
        (
            "LET(f,LAMBDA(x,x+1),F(A1)+f(2))",
            "_xlfn.LET(_xlpm.f,_xlfn.LAMBDA(_xlpm.x,_xlpm.x+1),_xlpm.f(A1)+_xlpm.f(2))",
        ),
        // Only where the name counts, and not in its own value.
        (
            "LET(f,G(1),g,LAMBDA(x,x),g(f))+g(1)",
            "_xlfn.LET(_xlpm.f,G(1),_xlpm.g,_xlfn.LAMBDA(_xlpm.x,_xlpm.x),_xlpm.g(_xlpm.f))+G(1)",
        ),
        // A function keeps its meaning beside a value of that name.
        (
            "LET(max,3,MAX(max,1))",
            "_xlfn.LET(_xlpm.max,3,MAX(_xlpm.max,1))",
        ),
        (
            "LET(f,SUM,g,f,f(A1:A3)+n)",
            "_xlfn.LET(_xlpm.f,_xleta.SUM,_xlpm.g,_xlpm.f,_xlpm.f(A1:A3)+n)",
        ),
        (
            "MAP(A1:A3,IF(B1,ABS,(SQRT)))",
            "_xlfn.MAP(A1:A3,IF(B1,_xleta.ABS,(_xleta.SQRT)))",
        ),
        (
            "LET(f,LAMBDA(g,g(4)),f(SQRT))",
            "_xlfn.LET(_xlpm.f,_xlfn.LAMBDA(_xlpm.g,_xlpm.g(4)),_xlpm.f(_xleta.SQRT))",
        ),
    ] {
        let got = file(shown);
        assert_eq!(got, stored);
        let back = heseb::formula::parse::parse_stored(&got).unwrap();
        assert_eq!(
            Printer {
                dialect: Dialect::File,
                this_table: None,
                prefix: &file_prefix
            }
            .print(&back),
            stored
        );
    }
    // Nothing is guessed in a file, nor where the workbook has the name.
    let stored = heseb::formula::parse::parse_stored("MAP(A1:A3,N)").unwrap();
    let named = heseb::formula::parse::parse_with("MAP(A1:A3,N)", &|n| n == "N").unwrap();
    assert_eq!(stored, named);
    assert_ne!(stored, parse("MAP(A1:A3,N)").unwrap());
    for (f, want) in [
        ("LET(max,3,min,2,MAX(max,min))", 3.0),
        ("LAMBDA(n,SUM(n,1)+N(n))(2)", 5.0),
        ("LET(f,LAMBDA(g,g(4)),f(SQRT))", 2.0),
        ("LET(f,SUM,f(1,2,3))", 6.0),
        (
            "LET(f,LAMBDA(m,n,IF(n<2,1,n*m(m,n-1))),f(f,10))",
            3_628_800.0,
        ),
        ("1+2*3^2-4/2&\"\"", 0.0),
    ] {
        match one(f) {
            Value::Num(got) => assert_eq!(got, want, "{f}"),
            Value::Text(t) => assert_eq!(&*t, "17", "{f}"),
            other => panic!("{f}: {other:?}"),
        }
    }
}

#[test]
fn far_ends_and_huge_parameters() {
    for (f, want, tolerance) in [
        ("HYPGEOM.DIST(900,1000,50000,100000,TRUE)", 1.0, 0.0),
        (
            "HYPGEOM.DIST(12,20,50,100,TRUE)",
            0.894_646_658_617_642_8,
            1e-14,
        ),
        (
            "HYPGEOM.DIST(5,20,50,100,TRUE)",
            0.011_417_490_505_707_76,
            1e-13,
        ),
        ("T.DIST.2T(1.96,1E6)", 0.049_996_067_585_269_79, 1e-13),
        ("T.DIST.2T(1.96,1E10)", 0.049_995_790_324_169_74, 1e-13),
        ("T.DIST.2T(6,1E10)", 1.973_175_357_517_696_8e-9, 1e-13),
        ("T.INV.2T(1E-300,1)", 6.366_197_723_675_814e299, 1e-14),
        ("T.INV.2T(1E-200,2)", 1e100, 1e-14),
        // Both ask for the same place.
        (
            "CHISQ.INV(0.9999999999999999,5)-CHISQ.INV.RT(1.1102230246251565E-16,5)",
            0.0,
            0.0,
        ),
        ("BESSELJ(1E-120,1)", 5e-121, 1e-8),
        (
            "BESSELJ(0.00000999,2)/BESSELJ(0.00001001,2)",
            0.996_007_988_0,
            1e-9,
        ),
        (
            "SLOPE({1,2,4},{10000000000001,10000000000002,10000000000003})",
            1.5,
            1e-14,
        ),
        (
            "SUM(LINEST({1,2,4},{10000000000001,10000000000002,10000000000003})*{1,0})",
            1.5,
            1e-14,
        ),
        (
            "SUM(TREND({1,2,4},{10000000000001,10000000000002,10000000000003},10000000000004))",
            16.0 / 3.0,
            1e-14,
        ),
        ("SUM(TREND({1,2,4},{0.1,0.1,0.1},4))", 7.0 / 3.0, 1e-14),
    ] {
        near(f, want, tolerance);
    }
}

#[test]
fn lambdas_get_the_cells_of_a_range() {
    let cells: Vec<(&str, Value)> = [("A1", 1.0), ("A2", 2.0), ("A3", 3.0)]
        .map(|(at, n)| (at, Value::Num(n)))
        .into();
    for (f, want) in [
        ("SUM(MAP(A1:A3,LAMBDA(c,SUM(A1:c))))", 10.0),
        ("SUM(BYROW(A1:A3,LAMBDA(r,SUBTOTAL(9,r)*ROW(r))))", 14.0),
        ("SUM(BYCOL(A1:B4,LAMBDA(c,COUNTBLANK(c))))", 5.0),
        ("REDUCE(0,A1:A3,LAMBDA(a,v,a+v*ROW(v)))", 14.0),
        ("SUM(SCAN(0,A1:A3,LAMBDA(a,v,a+ROW(v))))", 10.0),
    ] {
        assert_eq!(run(&cells, f).0, Value::Num(want), "{f}");
    }
}

#[test]
fn an_empty_cell_as_an_option_counts_as_nothing() {
    let num = Value::Err(ErrKind::Num);
    for (f, want) in [
        ("WEEKDAY(5,K1)", num.clone()),
        ("WEEKDAY(5,)", num.clone()),
        ("WEEKDAY(5)", Value::Num(5.0)),
        ("DDB(1000,100,5,1,K1)", num.clone()),
        ("DB(1000,100,5,1,K1)", num),
        ("BINOM.DIST.RANGE(2,0.5,0,K1)", Value::Num(0.25)),
    ] {
        assert_eq!(one(f), want, "{f}");
    }
    for f in ["ERF(1,K1)", "WEEKNUM(5,K1)", "XMATCH(1,{1,2},0,K1)"] {
        assert!(!run(&[], f).1, "{f}");
    }
}

#[test]
fn formulas_that_go_deep_into_themselves() {
    let around = |open: &str, n: usize, shut: &str, inner: &str| {
        format!("{}{inner}{}", open.repeat(n), shut.repeat(n))
    };
    for body in [
        around("(", 60, ")", "m(m)"),
        around("ABS(", 55, ")", "m(m)"),
        around("IF(1,", 55, ")", "m(m)"),
        around("1+1*2^(", 55, ")", "m(m)"),
        "m(m)".into(),
        "SUM(MAP(1,LAMBDA(x,m(m))))".into(),
        "REDUCE(0,1,LAMBDA(a,b,m(m)))".into(),
        "IFERROR(BYROW({1},LAMBDA(a,m(m))),1)".into(),
    ] {
        let (_, known) = run(&[], &format!("LET(f,LAMBDA(m,{body}),f(f))"));
        assert!(!known, "{body}");
    }
    // As deep as a formula may be written, it is calculated.
    for f in [
        around("(", 64, ")", "1"),
        around("IF(1,", 64, ")", "1"),
        around("1-1*2^(", 40, ")", "1"),
    ] {
        assert!(run(&[], &f).1, "{f}");
    }
}

/// The examples of the help pages, and what follows from PCRE2.
#[test]
fn regular_expressions() {
    for (f, want) in [
        (r#"REGEXEXTRACT("10 apples","[0-9]+")"#, "10"),
        (r#"REGEXEXTRACT("DylanWilliams","[A-Z][a-z]+")"#, "Dylan"),
        (
            r#"TEXTJOIN("|",0,REGEXEXTRACT("DylanWilliams","[A-Z][a-z]+",1))"#,
            "Dylan|Williams",
        ),
        (
            r#"TEXTJOIN("|",0,REGEXEXTRACT("x 2024-May-Fri","(\d{4})-(\w+)-(\w+)",2))"#,
            "2024|May|Fri",
        ),
        (r#"REGEXREPLACE("tuttle","t","b")"#, "bubble"),
        (r#"REGEXREPLACE("Tuttle","t","b")"#, "Tubble"),
        (r#"REGEXREPLACE("Tuttle","t","b",,1)"#, "bubble"),
        (r#"REGEXREPLACE("aaa","a","b",2)"#, "aba"),
        (r#"REGEXREPLACE("aaa","a","b",-1)"#, "aab"),
        (r#"REGEXREPLACE("abc","x","b",5)"#, "abc"),
        (
            r#"REGEXREPLACE("SoniaBrown","([A-Z][a-z]+)([A-Z][a-z]+)","$2, $1")"#,
            "Brown, Sonia",
        ),
        (
            r#"REGEXREPLACE("0234568765","(\d{3})(\d{3})(\d{4})","($1)-$2-$3")"#,
            "(023)-456-8765",
        ),
        (
            r#"REGEXREPLACE("alex25@example.com","(?<=.).(?=[^@]*@)","*")"#,
            "a*****@example.com",
        ),
        (r#"REGEXREPLACE("Wow!!!","([!?])\1+","$1")"#, "Wow!"),
        (r#"REGEXREPLACE("big cat","\b(cat)\b","\U$1")"#, "big CAT"),
        (r#"REGEXREPLACE("one two","\b(\w)","\u$1")"#, "One Two"),
        (
            r#"REGEXREPLACE("1234567","(?<=\d)(?=(\d{3})+$)",".")"#,
            "1.234.567",
        ),
        (r#"REGEXREPLACE("5","\d","$$0 ${0}")"#, "$0 5"),
        (r#"REGEXREPLACE("ab","[a-z]","\U$0\E")"#, "AB"),
        (r#"REGEXREPLACE("ab cd","[a-z]+","\u$0")"#, "Ab Cd"),
    ] {
        assert_eq!(one(f), Value::text(want), "{f}");
    }
    assert_eq!(one(r#"REGEXTEST("a1","^\d")"#), Value::Bool(false));
    assert_eq!(
        one(r#"SUM(--REGEXTEST({"a1","b","c2"},"\d"))"#),
        Value::Num(2.0)
    );
    assert_eq!(one(r#"REGEXEXTRACT("a","b")"#), Value::Err(ErrKind::NA));
    assert_eq!(one(r#"REGEXTEST("a","b",2)"#), Value::Err(ErrKind::Value));
    // A search that would never end stops.
    let start = std::time::Instant::now();
    assert!(!run(&[], r#"REGEXTEST(REPT("a",30000)&"b","(a|a)*c")"#).1);
    assert!(!run(&[], r#"REGEXTEST(REPT("a",30000),"a*a*a*b")"#).1);
    // Texts that would grow far too long, and many groups for many matches
    assert_eq!(
        one(r#"REGEXREPLACE(REPT("a",30000),"a",REPT("$0",15000))"#),
        Value::Err(ErrKind::Value)
    );
    assert!(
        !run(
            &[],
            r#"REGEXREPLACE(REPT("a",30000),REPT("()",400)&"a","b")"#
        )
        .1
    );
    run(
        &[],
        r#"REGEXTEST(REPT("a",30000),"["&REPT("bc",8000)&"]*d")"#,
    );
    assert!(start.elapsed().as_secs() < 30, "{:?}", start.elapsed());
}

/// The order, the totals and the layout as in results that Excel stored in
/// workbooks others give out for practice; the data here is our own.
#[test]
fn data_in_groups() {
    let city = r#"{"City";"Rom";"Bonn";"Rom";"Oslo"}"#;
    let year = r#"{"Year";2024;2024;2025;2025}"#;
    let sales = r#"{"Sales";5;7;1;9}"#;
    let both = &format!("HSTACK({year},{city})");
    for (f, want) in [
        (
            format!("GROUPBY({city},{sales},SUM)"),
            "Bonn|7/Oslo|9/Rom|6/Total|22",
        ),
        (
            format!("GROUPBY({city},{sales},SUM,3,0)"),
            "City|Sales/Bonn|7/Oslo|9/Rom|6",
        ),
        (
            format!("GROUPBY({city},{sales},AVERAGE,1,-1,-1)"),
            "Total|5.5/Rom|3/Oslo|9/Bonn|7",
        ),
        (
            format!("GROUPBY({city},{sales},SUM,,0,-2)"),
            "Oslo|9/Bonn|7/Rom|6",
        ),
        (
            format!("GROUPBY({city},{sales},LAMBDA(x,ROWS(x)),,,,{sales}<>7)"),
            "Oslo|1/Rom|2/Total|3",
        ),
        (
            format!("GROUPBY(HSTACK({year},{city}),{sales},SUM,,0,{{-1,2}})"),
            "2025|Oslo|9/2025|Rom|1/2024|Bonn|7/2024|Rom|5",
        ),
        (
            format!("PIVOTBY({city},{year},{sales},SUM)"),
            "|2024|2025|Total/Bonn|7||7/Oslo||9|9/Rom|5|1|6/Total|12|10|22",
        ),
        (
            format!("PIVOTBY({city},{year},{sales},SUM,,0,-2,,-1)"),
            "|2025|2024|Total/Oslo|9||9/Bonn||7|7/Rom|1|5|6",
        ),
        // Subtotals.
        (
            format!("GROUPBY({both},{sales},SUM,3,2)"),
            "Year|City|Sales/2024|Bonn|7/2024|Rom|5/2024||12/2025|Oslo|9/2025|Rom|1/2025||10/Grand Total||22",
        ),
        (
            format!("GROUPBY({both},{sales},SUM,,-2)"),
            "Grand Total||22/2024||12/2024|Bonn|7/2024|Rom|5/2025||10/2025|Oslo|9/2025|Rom|1",
        ),
        (
            format!("GROUPBY({both},{sales},SUM,,2,3)"),
            "2025|Rom|1/2025|Oslo|9/2025||10/2024|Rom|5/2024|Bonn|7/2024||12/Grand Total||22",
        ),
        (
            format!("GROUPBY({both},{sales},SUM)"),
            "2024|Bonn|7/2024|Rom|5/2025|Oslo|9/2025|Rom|1/Total||22",
        ),
        (
            format!("PIVOTBY({both},,{sales},SUM,,,-3)"),
            "2024|Bonn|7/2024|Rom|5/2024||12/2025|Oslo|9/2025|Rom|1/2025||10/Grand Total||22",
        ),
        // Several functions: their names, and headers that are found.
        (
            format!("GROUPBY({city},{sales},HSTACK(SUM,COUNT))"),
            "|SUM|COUNT/City|Sales|Sales/Bonn|7|1/Oslo|9|1/Rom|6|2/Total|22|4",
        ),
        (
            format!("GROUPBY({city},{sales},HSTACK(SUM,COUNT),1,0)"),
            "|SUM|COUNT/Bonn|7|1/Oslo|9|1/Rom|6|2",
        ),
        (
            format!("GROUPBY({city},{sales},VSTACK(SUM,COUNT),3,0)"),
            "City||Sales/Bonn|SUM|7/Bonn|COUNT|1/Oslo|SUM|9/Oslo|COUNT|1/Rom|SUM|6/Rom|COUNT|2",
        ),
        (
            format!("PIVOTBY({city},{year},{sales},HSTACK(SUM,COUNT),,,,0)"),
            "|Year|||/|2024|2024|2025|2025/|SUM|COUNT|SUM|COUNT/City|Sales|Sales|Sales|Sales/Bonn|7|1||/Oslo|||9|1/Rom|5|1|1|1/Total|12|2|10|2",
        ),
        // Several columns, and several levels across.
        (
            format!("GROUPBY({city},HSTACK({sales},{sales}),SUM,3,0)"),
            "City|Sales|Sales/Bonn|7|7/Oslo|9|9/Rom|6|6",
        ),
        (
            format!("PIVOTBY({year},{city},{sales},SUM,3)"),
            "|City|||/|Bonn|Oslo|Rom|Total/Year|Sales|Sales|Sales|Sales/2024|7||5|12/2025||9|1|10/Total|7|9|6|22",
        ),
        (
            format!("PIVOTBY({year},{both},{sales},SUM)"),
            "|2024|2024|2025|2025|Total/|Bonn|Rom|Oslo|Rom|/2024|7|5|||12/2025|||9|1|10/Total|7|5|9|1|22",
        ),
        (
            format!("PIVOTBY(,{city},{sales},SUM)"),
            "Bonn|Oslo|Rom|Total/7|9|6|22",
        ),
        // Shares.
        (
            format!("GROUPBY({year},{sales},PERCENTOF,,0)"),
            "2024|0.545454545454545/2025|0.454545454545455",
        ),
        (
            format!("PIVOTBY({city},{year},{sales},PERCENTOF,,0,,0)"),
            "|2024|2025/Bonn|0.583333333333333|/Oslo||0.9/Rom|0.416666666666667|0.1",
        ),
        (
            format!("PIVOTBY({city},{year},{sales},LAMBDA(a,b,SUM(a)&\" of \"&SUM(b)),,,,,,,1)"),
            "|2024|2025|Total/Bonn|7 of 7||7 of 7/Oslo||9 of 9|9 of 9/Rom|5 of 6|1 of 6|6 of 6/Total|12 of 22|10 of 22|22 of 22",
        ),
        (
            format!("PIVOTBY({city},{year},{sales},LAMBDA(a,b,SUM(a)&\" of \"&SUM(b)),,0,,0,,,2)"),
            "|2024|2025/Bonn|7 of 22|/Oslo||9 of 22/Rom|5 of 22|1 of 22",
        ),
        (
            format!("PIVOTBY({both},{city},{sales},LAMBDA(a,b,SUM(a)&\" of \"&SUM(b)),,0,,0,,,4)"),
            "||Bonn|Oslo|Rom/2024|Bonn|7 of 7||/2024|Rom|||5 of 5/2025|Oslo||9 of 9|/2025|Rom|||1 of 1",
        ),
        (
            format!("PIVOTBY({city},{both},{sales},LAMBDA(a,b,SUM(a)&\" of \"&SUM(b)),,0,,0,,,3)"),
            "|2024|2024|2025|2025/|Bonn|Rom|Oslo|Rom/Bonn|7 of 7|||/Oslo|||9 of 9|/Rom||5 of 5||1 of 1",
        ),
    ] {
        let text = format!(r#"TEXTJOIN("/",FALSE,BYROW({f},LAMBDA(r,TEXTJOIN("|",FALSE,r))))"#);
        assert_eq!(one(&text), Value::text(want), "{f}");
    }
    for f in [
        format!("GROUPBY({city},{sales},SUM,,2)"),
        format!("GROUPBY({city},{{1;2}},SUM)"),
        format!("GROUPBY({city},{sales},SUM,,,3)"),
        format!("GROUPBY({both},{sales},SUM,,3)"),
        format!("PIVOTBY({city},{year},{sales},SUM,,2)"),
        format!("GROUPBY({city},{sales},SUM,,,,{{TRUE}})"),
    ] {
        assert_eq!(one(&f), Value::Err(ErrKind::Value), "{f}");
    }
}

/// Four functions newer than the file format are stored without the mark of
/// such, and Excel does not know them with it.
#[test]
fn new_functions_are_stored_as_excel_stores_them() {
    use heseb::formula::functions::file_prefix;
    for name in [
        "NETWORKDAYS.INTL",
        "WORKDAY.INTL",
        "ISO.CEILING",
        "ECMA.CEILING",
        "SUM",
    ] {
        assert_eq!(file_prefix(name), "", "{name}");
    }
    for name in ["AGGREGATE", "CEILING.PRECISE", "IMTAN", "XLOOKUP"] {
        assert_eq!(file_prefix(name), "_xlfn.", "{name}");
    }
    assert_eq!(file_prefix("FILTER"), "_xlfn._xlws.");
}

/// Found by comparing with what Excel stored in other people's workbooks.
#[test]
fn as_excel_stored_it() {
    let cells = &[
        ("A1", Value::text("foo")),
        ("B1", Value::text("foo")),
        ("C1", Value::text("bar")),
        ("D1", Value::text("baz")),
        ("E1", Value::text("bar")),
        ("A2", Value::Num(1.0)),
        ("B2", Value::Num(2.0)),
        ("C2", Value::Num(4.0)),
        ("D2", Value::Num(8.0)),
        ("E2", Value::Num(16.0)),
        ("F1", Value::Err(ErrKind::Div0)),
    ];
    for (f, want) in [
        // Every criterion of a list counts, in each of the functions.
        (r#"SUM(COUNTIFS(A1:E1,{"bar","baz"}))"#, 3.0),
        (r#"SUM(SUMIFS(A2:E2,A1:E1,{"bar","baz"}))"#, 28.0),
        (
            r#"SUM(SUMIFS(A2:E2,A1:E1,{"bar","foo"},A2:E2,{">1";">3"}))"#,
            42.0,
        ),
        (r#"SUM(AVERAGEIFS(A2:E2,A1:E1,{"bar","baz"}))"#, 18.0),
        (r#"SUM(MAXIFS(A2:E2,A1:E1,{"foo","bar"}))"#, 18.0),
        (r#"SUM(MINIFS(A2:E2,A1:E1,{"foo","bar"}))"#, 5.0),
        // The average starts where its range starts, however long that is.
        (r#"AVERAGEIF(A1:E1,"bar",A2)"#, 10.0),
        // An error is something to count.
        ("COUNTIF(A1:F1,1/0)", 1.0),
        ("COUNTIFS(A1:F1,1/0)", 1.0),
        ("COUNTIF(A1:F1,NA())", 0.0),
        // As many values, lying another way.
        ("SUMX2MY2({1;2;3},{1,1,1})", 11.0),
        // The day before the first of January 1900.
        ("EDATE(0,0)", 0.0),
        ("EDATE(0,1)", 31.0),
        // Halving stops where it meets the value.
        (
            r#"HLOOKUP("m",{"k","d","b","m","l","a","a";1,2,3,4,5,6,7},2)"#,
            4.0,
        ),
        (r#"LOOKUP("d",{"d","b","s","r","a"},{1,2,3,4,5})"#, 1.0),
        ("MATCH(2,{1,2,2,2,3})", 4.0),
        ("MATCH(5,{1,2,2,2,3})", 5.0),
        (r#"MATCH(1E+306,{1,"a",3,"b","c","d","e"})"#, 3.0),
        // A list of places, of conditions, of things to sort by.
        (
            r#"VLOOKUP("bar",CHOOSE({1,2},{"foo";"bar"},{7;9}),2,0)"#,
            9.0,
        ),
        ("SUM(IFS({1;5;9}<3,10,{1;5;9}<7,{1;20;3},TRUE,300))", 330.0),
        (r#"SUM(SWITCH({1,2,3},1,10,2,20,300))"#, 330.0),
        ("INDEX(SORT({2,1;1,9;1,3},{1,2}),1,2)", 3.0),
        ("INDEX(SORT({2,1;1,9;1,3},{1,2},{1,-1}),1,2)", 9.0),
        // Several functions read the first line.
        ("SUM(BYROW({1,2;30,40},HSTACK(SUM,MAX)))", 5.0),
        ("ROWS(BYCOL({1,2;30,40},VSTACK(SUM,MAX,MIN)))", 3.0),
        // The end counts in the year of the start.
        ("DATEDIF(DATE(2021,12,25),DATE(2024,8,10),\"yd\")", 228.0),
    ] {
        assert_eq!(run(cells, f), (Value::Num(want), true), "{f}");
    }
    for (f, want) in [
        ("SUMX2MY2({1;2;3},{1,1})", ErrKind::NA),
        (r#"SUMXMY2({1;2},{"a";"b"})"#, ErrKind::Div0),
        (r#"MODE(1,"1",2)"#, ErrKind::Value),
        (r#"SUMPRODUCT("4",2)"#, ErrKind::Value),
        ("COUNTIF(1/0,1)", ErrKind::Div0),
    ] {
        assert_eq!(one(f), Value::Err(want), "{f}");
    }
    for f in [
        "XLOOKUP(5,{1,9,3,7},{1,2,3,4},0,1,2)",
        r#"ADDRESS(1,1,1,TRUE,"[Book]S")"#,
        "MODE(H9,2,2)",
    ] {
        assert!(!run(cells, f).1, "{f}");
    }
}

#[test]
fn texts_that_say_numbers_are_shown_as_numbers() {
    for (f, want) in [
        (r#"TEXT("12.5","0.00")"#, "12.50"),
        (r#"TEXT("5","000")"#, "005"),
        (r#"TEXT(MID("x19900307",2,8),"0000-00-00")"#, "1990-03-07"),
        (r#"TEXT("1/2/2024","yyyy")"#, "2024"),
        (r#"TEXT("10:30","h:mm AM/PM")"#, "10:30 AM"),
        (r#"TEXT("abc","0.00")"#, "abc"),
        (r#"TEXT("7","@")"#, "7"),
        (r#"TEXT(4.56,"0.0x")"#, "4.6x"),
    ] {
        assert_eq!(one(f), Value::Text(want.into()), "{f}");
    }
    assert_eq!(one(r#""$5"+0"#), Value::Num(5.0));
    assert_eq!(one(r#""$"+0"#), Value::Err(ErrKind::Value));
}

#[test]
fn nothing_is_found_as_nothing() {
    let cells: &[(&str, Value)] = &[
        ("A1", Value::Num(0.0)),
        ("A3", Value::Num(3.0)),
        ("B1", Value::Num(10.0)),
        ("B2", Value::Num(20.0)),
        ("B3", Value::Num(30.0)),
    ];
    for (f, want) in [
        ("XLOOKUP(A9,A1:A3,B1:B3)", 20.0),
        ("XLOOKUP(,A1:A3,B1:B3)", 20.0),
        ("XMATCH(A9,A1:A3)", 2.0),
        ("MATCH(A9,A1:A3,0)", 1.0),
    ] {
        assert_eq!(run(cells, f), (Value::Num(want), true), "{f}");
    }
    assert_eq!(one("XMATCH(\"\",{1,2})"), Value::Err(ErrKind::NA));
}

#[test]
fn what_is_not_known_stays_with_excel() {
    for f in [
        r#"TEXT("007","@")"#,
        r#"TEXT(1,"0.0 bbbb")"#,
        r#"TEXT(-1,"[h]:mm;@")"#,
        r#"TEXT(0.5,"s.0000")"#,
        r#""5$"+0"#,
        r#""€5"+0"#,
        "MATCH(3,{5,3,3,1},-1)",
        "MATCH(3,{1,5,3},-1)",
        "INDEX(A1:B6,3)",
        "MAP({1,2},{1,2,3},LAMBDA(a,b,a+b))",
        "TOCOL(A1:A6,5)",
        "XLOOKUP(\"\",A1:A3,B1:B3)",
        "XMATCH(A9,{1,2},1)",
    ] {
        assert!(!run(&[], f).1, "{f}");
    }
    assert_eq!(one("MATCH(3,{5,3,2,2,1},-1)"), Value::Num(2.0));
}

#[test]
fn cells_next_to_a_result_of_unknown_size_are_not_empty() {
    let known = |formulas: &[(&str, &str)], asked: &str| {
        let mut eng = Engine::new();
        eng.add_sheet("S");
        eng.set_value(0, CellRef::parse("A9").unwrap(), Value::Num(7.0));
        let mut last = 0;
        for (at, f) in formulas.iter().chain([&("Z1", asked)]) {
            let expr = Arc::new(parse(f).unwrap());
            last = eng.set_formula(0, CellRef::parse(at).unwrap(), expr, None);
        }
        eng.calculate();
        !matches!(eng.formulas[last as usize].outcome, Outcome::Unknown(_))
    };
    for size in ["RANDARRAY(3)", "SEQUENCE(1100000)", "SORT(H1:H9,1,{1,1})"] {
        let a1 = [("A1", size)];
        for f in [
            "A2+10",
            "COUNT(A2:A8)",
            "SUM(A:A)",
            "COUNTBLANK(B2:B9)",
            "B1",
        ] {
            assert!(!known(&a1, f), "{size}: {f}");
        }
        // What stands below ends it, and above it there is nothing.
        for f in ["A10+1", "COUNT(A9:A20)", "SUM(A10:C20)"] {
            assert!(known(&a1, f), "{size}: {f}");
        }
    }
    assert!(known(&[("A3", "RANDARRAY(3)")], "COUNT(A1:A2)"));
    assert!(!known(&[("A1", "RANDARRAY(3)"), ("A4", "1+1")], "A2"));
    assert!(known(&[("A1", "RANDARRAY(3)"), ("A4", "1+1")], "A5"));
    assert!(known(&[("A1", "SEQUENCE(3)")], "A2+A7"));
}

#[test]
fn formulas_as_texts_and_lines_without_a_rest() {
    let formula = |f: &str| {
        let mut eng = Engine::new();
        eng.add_sheet("S");
        eng.set_formula(
            0,
            CellRef::parse("A1").unwrap(),
            Arc::new(parse(f).unwrap()),
            None,
        );
        let ask = Arc::new(parse("FORMULATEXT(A1)").unwrap());
        let i = eng.set_formula(0, CellRef::parse("B1").unwrap(), ask, None);
        eng.calculate();
        eng.formulas[i as usize].outcome.clone()
    };
    assert_eq!(
        formula("MATCH(9.99999999999999E+307,C:C)"),
        Outcome::Value(Value::Text("=MATCH(9.99999999999999E+307,C:C)".into()))
    );
    assert!(matches!(
        formula("1+123456789012345678"),
        Outcome::Unknown(_)
    ));
    assert_eq!(one("INDEX(LINEST({2;4;6},{1;2;3}),1)"), Value::Num(2.0));
    assert!(!run(&[], "SUM(LINEST({2;4;6},{1;2;3},TRUE,TRUE))").1);
}
