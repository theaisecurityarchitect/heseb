//! A formula beside the data the formulas compared with Excel use: it is
//! read, checked and calculated, or refused, and never brings Heseb down.

#![no_main]

use libfuzzer_sys::fuzz_target;

const DATA: &str = include_str!("../../crates/heseb/tests/excel/data.json");

fuzz_target!(|data: &[u8]| {
    let Ok(formula) = std::str::from_utf8(data) else {
        return;
    };
    let _ = heseb::formula::parse(formula);
    let Ok(mut doc) = serde_json::from_str::<serde_json::Value>(DATA) else {
        return;
    };
    doc["heseb"] = 1.into();
    let Some(sheets) = doc["sheets"].as_array_mut() else {
        return;
    };
    sheets.push(serde_json::json!({
        "name": "F",
        "cells": { "A1": 3, "A2": "x", "B1": { "formula": formula } }
    }));
    let _ = heseb::render(&doc.to_string(), &heseb_fuzz::limits());
});
