//! Bytes that may or may not be a ZIP file are read, and a cell is changed.

#![no_main]

use libfuzzer_sys::fuzz_target;

const CHANGE: &str = r#"{ "heseb": 1, "cells": { "Sheet1": { "A1": 1 } } }"#;

fuzz_target!(|data: &[u8]| {
    let limits = heseb_fuzz::limits();
    let _ = heseb::edit::inspect(data, &limits);
    let _ = heseb::edit::edit(data, CHANGE, &limits);
});
