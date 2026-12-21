//! Writes the first inputs of each fuzz target into `fuzz/corpus/<target>`:
//! the examples, the JSON shown in the docs, the formulas compared with
//! Excel, and workbooks Heseb wrote and Excel saved again during the checks
//! (`target/excel-probe`), where they are. Run from the root of the
//! repository: `cargo +nightly run --manifest-path fuzz/Cargo.toml --bin seeds`.

use std::fs;
use std::path::{Path, PathBuf};

/// Workbooks larger than this make the fuzzer slow and are left out.
const LARGEST: u64 = 400 << 10;

fn main() {
    let root = PathBuf::from(".");
    let corpus = root.join("fuzz/corpus");
    let limits = heseb_fuzz::limits();

    let mut descriptions = Vec::new();
    for dir in ["examples", "target/excel-probe/o"] {
        for path in files(&root.join(dir), "json") {
            if let Ok(text) = fs::read_to_string(&path) {
                if text.contains("\"heseb\"") && text.len() < LARGEST as usize {
                    descriptions.push(text);
                }
            }
        }
    }
    let mut changes = Vec::new();
    for (doc, into) in [
        ("FORMAT.md", &mut descriptions),
        ("EDITING.md", &mut changes),
    ] {
        let text = fs::read_to_string(root.join("docs").join(doc)).unwrap_or_default();
        into.extend(blocks(&text));
    }
    if changes.is_empty() {
        changes.push(r#"{ "heseb": 1, "cells": { "Sheet1": { "A1": 1 } } }"#.to_owned());
    }

    let mut formulas = Vec::new();
    for path in files(&root.join("crates/heseb/tests/excel"), "tsv") {
        let text = fs::read_to_string(&path).unwrap_or_default();
        formulas.extend(
            text.lines()
                .filter_map(|l| l.split('\t').next())
                .filter(|f| !f.is_empty())
                .map(str::to_owned),
        );
    }

    let mut books = Vec::new();
    for json in descriptions
        .iter()
        .filter(|j| j.contains("\"sheets\""))
        .take(40)
    {
        if let Ok(done) = heseb::render(json, &limits) {
            books.push(done.xlsx);
        }
    }
    for dir in ["out", "target/excel-probe/o"] {
        for path in files(&root.join(dir), "xlsx") {
            let small = fs::metadata(&path).is_ok_and(|m| m.len() < LARGEST);
            if small {
                if let Ok(bytes) = fs::read(&path) {
                    books.push(bytes);
                }
            }
        }
    }

    write(
        &corpus.join("render"),
        descriptions.iter().map(String::as_bytes),
    );
    write(
        &corpus.join("formula"),
        formulas.iter().map(String::as_bytes),
    );
    write(&corpus.join("zip"), books.iter().map(Vec::as_slice));
    let plain: Vec<_> = books
        .iter()
        .filter_map(|b| heseb_fuzz::plain_of(b"", b))
        .collect();
    write(&corpus.join("book"), plain.iter().map(Vec::as_slice));
    let asked: Vec<_> = books
        .iter()
        .enumerate()
        .filter_map(|(i, b)| heseb_fuzz::plain_of(changes[i % changes.len()].as_bytes(), b))
        .collect();
    write(&corpus.join("edit"), asked.iter().map(Vec::as_slice));
    let locked: Vec<_> = books
        .iter()
        .filter(|b| b.len() < 40 << 10)
        .take(20)
        .filter_map(|b| office_lock::lock(b, "fuzz").ok())
        .collect();
    write(&corpus.join("unlock"), locked.iter().map(Vec::as_slice));
}

/// The files with this extension in a directory, sorted.
fn files(dir: &Path, ext: &str) -> Vec<PathBuf> {
    let mut out: Vec<_> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == ext))
        .collect();
    out.sort();
    out
}

/// The blocks marked as JSON in a Markdown text.
fn blocks(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut now: Option<String> = None;
    for line in text.lines() {
        match &mut now {
            None if line.trim_start().starts_with("```json") => now = Some(String::new()),
            Some(block) if line.trim_start().starts_with("```") => {
                out.push(std::mem::take(block));
                now = None;
            }
            Some(block) => {
                block.push_str(line);
                block.push('\n');
            }
            None => {}
        }
    }
    out
}

fn write<'a>(dir: &Path, inputs: impl Iterator<Item = &'a [u8]>) {
    fs::create_dir_all(dir).expect("a directory for the inputs");
    let mut n = 0;
    for (i, input) in inputs.enumerate() {
        fs::write(dir.join(format!("seed-{i:04}")), input).expect("an input written");
        n += 1;
    }
    println!("{}: {n}", dir.display());
}
