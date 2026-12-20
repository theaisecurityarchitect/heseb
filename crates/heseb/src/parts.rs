//! The format in parts, for authors who cannot read all of it at once: the
//! schema with only what one kind of content needs, and a short example of it.

use std::collections::BTreeSet;

use serde_json::{Map, Value, json};

/// One part of the format.
struct Part {
    name: &'static str,
    /// What it is for.
    about: &'static str,
    /// What of the workbook belongs to it, besides its sheets.
    workbook: &'static [&'static str],
    /// What of a sheet belongs to it, besides its name.
    sheet: &'static [&'static str],
    /// Whether every property of the look of a cell is wanted.
    looks: bool,
    example: &'static str,
}

/// The parts that change existing workbooks have schemas of their own.
const EDIT: &str = "edit";
const ADD: &str = "add";
const ADD_CHART: &str = "add-chart";
const ADD_PIVOT: &str = "add-pivot";
const LAYOUT: &str = "layout";

/// What "add" leaves to "add-chart" and "add-pivot".
const CHARTS: &[&str] = &["charts", "sparklines"];
const PIVOTS: &[&str] = &["pivots", "slicers", "timelines"];

const PARTS: &[Part] = &[
    Part {
        name: "cells",
        about: "cells with values, dates and formulas, in rows or by their place",
        workbook: &["names", "currency", "lang", "region"],
        sheet: &["rows", "cells", "columns", "merge", "freeze"],
        looks: false,
        example: include_str!("parts/cells.json"),
    },
    Part {
        name: "style",
        about: "named styles, borders, fonts, colours and sizes",
        workbook: &["styles", "theme"],
        sheet: &[
            "rows",
            "cells",
            "columns",
            "row_heights",
            "gridlines",
            "tab_color",
        ],
        looks: true,
        example: include_str!("parts/style.json"),
    },
    Part {
        name: "table",
        about: "tables with calculated columns, totals and filters",
        workbook: &["data", "currency"],
        sheet: &["tables", "freeze"],
        looks: false,
        example: include_str!("parts/table.json"),
    },
    Part {
        name: "chart",
        about: "charts of every kind and small ones inside cells",
        workbook: &[],
        sheet: &["rows", "charts", "sparklines"],
        looks: false,
        example: include_str!("parts/chart.json"),
    },
    Part {
        name: "pivot",
        about: "pivot tables over a table, slicers for both, and timelines",
        workbook: &[],
        sheet: &["tables", "pivots", "slicers", "timelines"],
        looks: false,
        example: include_str!("parts/pivot.json"),
    },
    Part {
        name: "conditional",
        about: "looks that depend on values: colours, bars, icons",
        workbook: &[],
        sheet: &["rows", "conditional"],
        looks: false,
        example: include_str!("parts/conditional.json"),
    },
    Part {
        name: "validation",
        about: "rules and lists for what people type, and protected sheets",
        workbook: &[],
        sheet: &["rows", "validations", "protect"],
        looks: false,
        example: include_str!("parts/validation.json"),
    },
    Part {
        name: "shape",
        about: "pictures, text boxes, shapes and lines above the cells",
        workbook: &[],
        sheet: &["rows", "images", "text_boxes", "shapes"],
        looks: false,
        example: include_str!("parts/shape.json"),
    },
    Part {
        name: "print",
        about: "paper, margins, headers and page breaks",
        workbook: &["info"],
        sheet: &["rows", "print"],
        looks: false,
        example: include_str!("parts/print.json"),
    },
];

/// The changes for the workbook that the example "table" makes.
const EDIT_EXAMPLE: &str = include_str!("parts/edit.json");
const ADD_EXAMPLE: &str = include_str!("parts/add.json");
const ADD_CHART_EXAMPLE: &str = include_str!("parts/add-chart.json");
const ADD_PIVOT_EXAMPLE: &str = include_str!("parts/add-pivot.json");
const LAYOUT_EXAMPLE: &str = include_str!("parts/layout.json");

/// What few cells need; "style" has it.
const RARE_LOOKS: &[&str] = &[
    "border",
    "font",
    "hide_formula",
    "indent",
    "locked",
    "rotate",
    "script",
    "shrink",
    "strike",
    "underline",
    "valign",
    "weight",
];

/// The names of the parts, each with what it is for.
pub fn parts() -> impl Iterator<Item = (&'static str, &'static str)> {
    let edit = (EDIT, "changes to an existing workbook");
    let add = (
        ADD,
        "pictures, shapes, rules, notes and links that an existing workbook gets or loses",
    );
    let add_chart = (
        ADD_CHART,
        "charts and sparklines that an existing workbook gets or loses",
    );
    let add_pivot = (
        ADD_PIVOT,
        "pivot tables and slicers that an existing workbook gets or loses",
    );
    let layout = (
        LAYOUT,
        "merged cells, tables over cells, view, protection and print of an existing workbook",
    );
    let parts = PARTS.iter().map(|p| (p.name, p.about));
    parts.chain([edit, add, add_chart, add_pivot, layout])
}

fn unknown(name: &str) -> String {
    let names: Vec<&str> = parts().map(|p| p.0).collect();
    let hint = crate::decode::closest(name, names.iter().copied())
        .map_or(String::new(), |c| format!("did you mean \"{c}\"? "));
    let name: String = name.chars().take(60).collect();
    format!(
        "there is no part \"{name}\" ({hint}there are: {})",
        names.join(", ")
    )
}

/// A short workbook that shows a part. Those of "edit", "add", "add-chart",
/// "add-pivot" and "layout" hold changes for the workbook that "table" makes.
pub fn example(name: &str) -> Result<&'static str, String> {
    if name == EDIT {
        return Ok(EDIT_EXAMPLE);
    }
    if name == ADD {
        return Ok(ADD_EXAMPLE);
    }
    if name == ADD_CHART {
        return Ok(ADD_CHART_EXAMPLE);
    }
    if name == ADD_PIVOT {
        return Ok(ADD_PIVOT_EXAMPLE);
    }
    if name == LAYOUT {
        return Ok(LAYOUT_EXAMPLE);
    }
    let part = PARTS.iter().find(|p| p.name == name);
    part.map(|p| p.example).ok_or_else(|| unknown(name))
}

/// The JSON Schema of one part, or of several with commas between them. What
/// it allows, the whole one allows too.
pub fn schema_of(names: &str) -> Result<Value, String> {
    let own = [EDIT, ADD, ADD_CHART, ADD_PIVOT, LAYOUT];
    if own.contains(&names) {
        return Ok(changes(names));
    }
    let mut wanted: Vec<&Part> = Vec::new();
    for name in names.split(',').map(str::trim) {
        match PARTS.iter().find(|p| p.name == name) {
            Some(p) => wanted.push(p),
            None if own.contains(&name) => {
                return Err(format!(
                    "\"{name}\" has a schema of its own; ask for it alone"
                ));
            }
            None => return Err(unknown(name)),
        }
        if wanted.len() > PARTS.len() {
            return Err("a part is named more than once".into());
        }
    }
    let mut whole = crate::schema();
    let Value::Object(mut defs) = whole["$defs"].take() else {
        return Err("the schema has no parts".into());
    };
    let mut keep = |def: &str, test: &dyn Fn(&str) -> bool| {
        let props = defs.get_mut(def).and_then(|d| d.get_mut("properties"));
        if let Some(Value::Object(props)) = props {
            props.retain(|k, _| test(k));
        }
    };
    keep("Workbook", &|k| {
        matches!(k, "heseb" | "sheets") || wanted.iter().any(|p| p.workbook.contains(&k))
    });
    keep("Sheet", &|k| {
        k == "name" || wanted.iter().any(|p| p.sheet.contains(&k))
    });
    if !wanted.iter().any(|p| p.looks) {
        for def in ["Cell", "Row", "Column", "TableColumn", "Conditional"] {
            keep(def, &|k| !RARE_LOOKS.contains(&k));
        }
    }
    let defs = needed(defs, "Workbook");
    let others: Vec<&str> = PARTS.iter().map(|p| p.name).collect();
    Ok(json!({
        "$schema": whole["$schema"].take(),
        "title": whole["title"].take(),
        "description": format!(
            "Only what belongs to: {names}. There is more; the parts are {}, and several can be asked for together.",
            others.join(", ")
        ),
        "allOf": whole["allOf"].take(),
        "$defs": defs,
    }))
}

/// The schema of changes to a workbook that exists: what sheets get and lose
/// beside their cells, how they are laid out, or everything else.
fn changes(part: &str) -> Value {
    let mut whole = crate::edit::schema();
    let Value::Object(mut defs) = whole["$defs"].take() else {
        return whole;
    };
    let mut props = |def: &str, change: &dyn Fn(&mut Map<String, Value>)| {
        let props = defs.get_mut(def).and_then(|d| d.get_mut("properties"));
        if let Some(Value::Object(props)) = props {
            change(props);
        }
    };
    if part == ADD_PIVOT || part == ADD_CHART {
        let own = if part == ADD_PIVOT { PIVOTS } else { CHARTS };
        let kept = ["heseb", "add", "remove"];
        props("Edit", &|p| p.retain(|k, _| kept.contains(&k.as_str())));
        for def in ["EditAdd", "EditRemove"] {
            props(def, &|p| p.retain(|k, _| own.contains(&k.as_str())));
        }
    } else if part == ADD {
        for def in ["EditAdd", "EditRemove"] {
            props(def, &|p| {
                p.retain(|k, _| !PIVOTS.contains(&k.as_str()) && !CHARTS.contains(&k.as_str()));
            });
        }
        let kept = ["heseb", "add", "remove", "cells"];
        props("Edit", &|p| p.retain(|k, _| kept.contains(&k.as_str())));
        let kept = ["value", "formula", "date", "link", "note", "comment"];
        props("EditCell", &|p| p.retain(|k, _| kept.contains(&k.as_str())));
        props("Conditional", &|p| {
            p.retain(|k, _| !RARE_LOOKS.contains(&k.as_str()));
        });
    } else if part == LAYOUT {
        let kept = ["heseb", "layout", "cells"];
        props("Edit", &|p| p.retain(|k, _| kept.contains(&k.as_str())));
        let kept = ["value", "formula", "date"];
        props("EditCell", &|p| p.retain(|k, _| kept.contains(&k.as_str())));
    } else {
        props("Edit", &|p| {
            for other in [ADD, LAYOUT] {
                if let Some(Value::Object(one)) = p.get_mut(other) {
                    one.retain(|k, _| k == "type" || k == "description");
                }
            }
        });
    }
    whole["$defs"] = Value::Object(needed(defs, "Edit"));
    let others = match part {
        EDIT => "parts \"add\", \"add-chart\", \"add-pivot\" and \"layout\" have",
        ADD => "parts \"edit\", \"add-chart\" and \"add-pivot\" have",
        ADD_CHART | ADD_PIVOT => "parts \"edit\" and \"add\" have",
        _ => "part \"edit\" has",
    };
    whole["description"] = format!(
        "{} The {others} more.",
        whole["description"].as_str().unwrap_or_default()
    )
    .into();
    whole
}

/// Only the definitions that are named by what is left of one.
fn needed(defs: Map<String, Value>, root: &str) -> Map<String, Value> {
    let mut needed = BTreeSet::new();
    let mut look = vec![root.to_owned()];
    while let Some(name) = look.pop() {
        if let Some(def) = defs.get(&name) {
            named_in(def, &mut look);
        }
        needed.insert(name);
        look.retain(|n| !needed.contains(n));
    }
    defs.into_iter()
        .filter(|(k, _)| needed.contains(k))
        .collect()
}

/// Adds the names of the definitions a schema refers to.
fn named_in(schema: &Value, out: &mut Vec<String>) {
    let mut look = vec![schema];
    while let Some(v) = look.pop() {
        match v {
            Value::Object(map) => {
                let named = map.get("$ref").and_then(Value::as_str);
                out.extend(
                    named
                        .and_then(|r| r.strip_prefix("#/$defs/"))
                        .map(String::from),
                );
                look.extend(map.values());
            }
            Value::Array(list) => look.extend(list),
            _ => {}
        }
    }
}
