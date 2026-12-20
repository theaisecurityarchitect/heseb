//! The parts of the format for models that write workbooks, and the tasks
//! they are tried with.

#[allow(dead_code)]
#[path = "../../../evals/score.rs"]
mod score;

use heseb::{Limits, parts};
use serde_json::Value;

/// Whether everything `part` allows is in `whole` as well.
fn within(part: &Value, whole: &Value, at: &str) {
    match (part, whole) {
        (Value::Object(p), Value::Object(w)) => {
            for (k, v) in p {
                within(v, w.get(k).unwrap_or(&Value::Null), &format!("{at}/{k}"));
            }
        }
        _ => assert_eq!(part, whole, "{at}"),
    }
}

/// Whether a value keeps to the names of a schema.
fn fits(v: &Value, schema: &Value, defs: &Value) -> bool {
    if let Some(r) = schema["$ref"].as_str() {
        return fits(v, &defs[r.trim_start_matches("#/$defs/")], defs);
    }
    if let Some(any) = schema["anyOf"].as_array() {
        return any.iter().any(|s| fits(v, s, defs));
    }
    if let Some(all) = schema["allOf"].as_array() {
        return all.iter().all(|s| fits(v, s, defs));
    }
    let kind = match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    };
    let is = |t: &Value| t == kind || (t == "integer" && v.is_u64());
    let right = match &schema["type"] {
        Value::Null => true,
        Value::Array(ts) => ts.iter().any(is),
        t => is(t),
    };
    right
        && match v {
            Value::Array(list) => list.iter().all(|v| fits(v, &schema["items"], defs)),
            Value::Object(map) => map.iter().all(|(k, v)| {
                let known = &schema["properties"][k];
                match known {
                    Value::Null => match &schema["additionalProperties"] {
                        Value::Bool(b) => *b,
                        other => fits(v, other, defs),
                    },
                    known => fits(v, known, defs),
                }
            }),
            _ => true,
        }
}

#[test]
fn every_part_has_a_short_schema_and_an_example_that_keeps_to_it() {
    let limits = Limits::default();
    let whole = heseb::schema();
    for (name, _) in parts::parts() {
        let schema = parts::schema_of(name).expect(name);
        let text = schema.to_string();
        assert!(text.len() < 32_000, "{name}: {}", text.len());
        for used in text.split("\"#/$defs/").skip(1) {
            let used = used.split('"').next().expect("a name");
            assert!(schema["$defs"][used].is_object(), "{name}: {used}");
        }
        let example = parts::example(name).expect(name);
        let value: Value = serde_json::from_str(example).expect(name);
        assert!(fits(&value, &schema, &schema["$defs"]), "{name}");
        if ["edit", "add", "add-chart", "add-pivot", "layout"].contains(&name) {
            let whole = heseb::edit::schema();
            within(&schema["$defs"], &whole["$defs"], name);
            let table = parts::example("table").expect("the workbook it changes");
            let table = heseb::render(table, &limits).expect("written");
            let done = heseb::edit::edit(&table.xlsx, example, &limits).expect("changed");
            assert!(done.warnings.is_empty(), "{:?}", done.warnings);
        } else {
            within(&schema["$defs"], &whole["$defs"], name);
            let done = heseb::render(example, &limits).expect(name);
            assert!(done.warnings.is_empty(), "{name}: {:?}", done.warnings);
        }
    }
    let both = parts::schema_of("table, chart").expect("two parts");
    let sheet = &both["$defs"]["Sheet"]["properties"];
    assert!(sheet["tables"].is_object() && sheet["charts"].is_object());
    assert!(sheet["pivots"].is_null());
}

#[test]
fn wrong_parts_say_which_there_are() {
    for said in [
        parts::schema_of("tabel").expect_err("none"),
        parts::schema_of("chart,tabel").expect_err("none"),
        parts::example("tabel").expect_err("none"),
    ] {
        assert!(said.contains("did you mean \"table\"?"), "{said}");
        assert!(said.contains("cells, style, table"), "{said}");
    }
    assert!(parts::schema_of("table,edit").is_err());
    assert!(parts::schema_of("add,chart").is_err());
    assert!(parts::schema_of(&"table,".repeat(10_000)).is_err());
}

/// Every task can be done in more than one way, and wrong answers do not
/// pass.
#[test]
fn right_answers_pass_and_wrong_ones_do_not() {
    let limits = Limits::default();
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../evals/answers");
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .expect("the answers")
        .map(|f| {
            f.expect("a file")
                .file_name()
                .into_string()
                .expect("a name")
        })
        .collect();
    names.sort();
    let mut tried = 0;
    let mut faults: Vec<String> = Vec::new();
    for task in score::tasks() {
        let id = task["id"].as_str().expect("a name");
        let mine: Vec<&String> = names
            .iter()
            .filter(|n| n.split('-').next() == Some(id))
            .collect();
        let right = |n: &str| n[id.len()..].starts_with("-good");
        let good = mine.iter().filter(|n| right(n)).count();
        assert!(good >= 2 && mine.len() > good, "{id}: {mine:?}");
        for name in mine {
            tried += 1;
            let answer = std::fs::read_to_string(format!("{dir}/{name}")).expect(name);
            let value: Value = serde_json::from_str(&answer).expect(name);
            let file = if value["sheets"].is_null() {
                let given = task["make"]["given.xlsx"].as_str().expect(name);
                let book = parts::example(given).expect(name);
                let book = heseb::render(book, &limits).expect(name).xlsx;
                heseb::edit::edit(&book, &answer, &limits).expect(name).xlsx
            } else {
                heseb::render(&answer, &limits).expect(name).xlsx
            };
            let found = score::score(&task, &file).expect(name);
            if found.is_empty() != right(name) {
                faults.push(format!("{name}: {found:?}"));
            }
        }
        if let Some(text) = task["give"]["given.json"].as_str() {
            let said = heseb::render(text, &limits).expect_err(id).to_string();
            assert!(said.contains("did you mean \"bold\"?"), "{said}");
        }
    }
    assert!(faults.is_empty(), "{faults:#?}");
    assert_eq!(tried, names.len(), "an answer to no task");
}
