//! The charts of 2016 in the form Excel writes them. The writer does not know
//! them: it puts a box in their place, which stays in the file for programs
//! that do not know them either.
//!
//! Excel keeps no copy of the cells in these charts, so none is written.

use std::collections::HashMap;

use crate::addr::quote_sheet;
use crate::build::newer::{MAX_NAMED, point, shown};
use crate::build::{ChartRange, Content, Plan, PlanNewChart, SeriesName};
use crate::color::{Color, ThemeColor};
use crate::edit::patch::{coded, number_text};
use crate::formula::Value;
use crate::model::{Axis, ChartKind, Headings, LegendPosition, Quartiles};
use crate::numfmt::as_stored;
use crate::package::{Package, rels_of};
use crate::xml::{escape_attr, escape_text};

use super::comments::before_end;

const CX: &str = "http://schemas.microsoft.com/office/drawing/2014/chartex";
const STYLE: &str = "http://schemas.microsoft.com/office/drawing/2012/chartStyle";
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const RELATIONS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";

pub(super) fn any(plan: &Plan) -> bool {
    plan.sheets.iter().any(|s| !s.new_charts.is_empty())
}

/// The place of a chart, with the box the writer put there as what other
/// programs show. `n` is its number among those of the file.
pub(super) fn anchor(c: &PlanNewChart, n: usize, xml: &str) -> Option<String> {
    let start = xml.find("<xdr:sp ")?;
    let end = xml.find("</xdr:sp>")? + "</xdr:sp>".len();
    let shape = &xml[start..end];
    let id = shape.split(" id=\"").nth(1)?.split('"').next()?;
    let alt = match &c.body.alt {
        Some(a) if !a.is_empty() => format!(" descr=\"{}\"", escape_attr(&coded(a))),
        _ => String::new(),
    };
    let needs = match c.kind {
        ChartKind::Funnel => {
            "cx2=\"http://schemas.microsoft.com/office/drawing/2015/10/21/chartex\""
        }
        _ => "cx1=\"http://schemas.microsoft.com/office/drawing/2015/9/8/chartex\"",
    };
    Some(format!(
        "{}<mc:AlternateContent xmlns:mc=\"http://schemas.openxmlformats.org/markup-compatibility/2006\"><mc:Choice xmlns:{needs} Requires=\"{}\"><xdr:graphicFrame macro=\"\"><xdr:nvGraphicFramePr><xdr:cNvPr id=\"{id}\" name=\"Chart {id}\"{alt}/><xdr:cNvGraphicFramePr/></xdr:nvGraphicFramePr><xdr:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/></xdr:xfrm><a:graphic><a:graphicData uri=\"{CX}\"><cx:chart xmlns:cx=\"{CX}\" xmlns:r=\"{R}\" r:id=\"rIdNewer{n}\"/></a:graphicData></a:graphic></xdr:graphicFrame></mc:Choice><mc:Fallback>{shape}</mc:Fallback></mc:AlternateContent>{}",
        &xml[..start],
        &needs[..3],
        &xml[end..]
    ))
}

fn fill(c: Color) -> String {
    format!("<a:solidFill>{}</a:solidFill>", tint(c))
}

/// A colour as drawings write it, with the shades of the palette of Excel.
fn tint(c: Color) -> String {
    let (name, shade) = match c {
        Color::Rgb(r, g, b) => {
            return format!("<a:srgbClr val=\"{r:02X}{g:02X}{b:02X}\"/>");
        }
        Color::Tint(t, share) => {
            let (name, shade) = (super::shades::name(t), super::shades::in_drawing(share));
            return format!("<a:schemeClr val=\"{name}\">{shade}</a:schemeClr>");
        }
        Color::Theme(t, shade) => (t, usize::from(shade.min(5))),
    };
    let (name, steps): (String, [(u32, u32); 5]) = match name {
        ThemeColor::Background => ("bg1".into(), [(95, 0), (85, 0), (75, 0), (65, 0), (50, 0)]),
        ThemeColor::Text => (
            "tx1".into(),
            [(50, 50), (65, 35), (75, 25), (85, 15), (95, 5)],
        ),
        ThemeColor::Background2 => ("bg2".into(), [(90, 0), (75, 0), (50, 0), (25, 0), (10, 0)]),
        ThemeColor::Text2 => (
            "tx2".into(),
            [(20, 80), (40, 60), (60, 40), (75, 0), (50, 0)],
        ),
        ThemeColor::Accent(n) => (
            format!("accent{n}"),
            [(20, 80), (40, 60), (60, 40), (75, 0), (50, 0)],
        ),
    };
    let step = shade.checked_sub(1).map(|s| steps[s]);
    let part = |tag: &str, v: u32| match v {
        0 => String::new(),
        v => format!("<a:{tag} val=\"{v}000\"/>"),
    };
    let more = step.map_or(String::new(), |(m, o)| {
        format!("{}{}", part("lumMod", m), part("lumOff", o))
    });
    format!("<a:schemeClr val=\"{name}\">{more}</a:schemeClr>")
}

fn formula(plan: &Plan, r: &ChartRange) -> String {
    let (a, b) = (r.range.first(), r.range.last());
    let at = |c: crate::addr::CellRef| format!("${}${}", crate::addr::col_name(c.col), c.row + 1);
    let cells = match a == b {
        true => at(a),
        false => format!("{}:{}", at(a), at(b)),
    };
    let sheet = quote_sheet(&plan.sheets[r.sheet].name);
    escape_text(&format!("{sheet}!{cells}")).into_owned()
}

/// The number a cell holds.
fn number(plan: &Plan, at: (usize, u32, u32)) -> Option<f64> {
    let cell = plan.sheets[at.0].cells.get(&(at.1, at.2))?;
    match &cell.content {
        Content::Number(n) => Some(*n),
        Content::Formula(f) => match f.result {
            Some(Value::Num(n)) => Some(n),
            _ => None,
        },
        Content::Spilled(Value::Num(n)) => Some(*n),
        _ => None,
    }
}

/// Points with colours of their own.
fn colored(points: &[(usize, Color)]) -> String {
    let one = |(i, c): &(usize, Color)| {
        format!(
            "<cx:dataPt idx=\"{i}\"><cx:spPr>{}</cx:spPr></cx:dataPt>",
            fill(*c)
        )
    };
    points.iter().map(one).collect()
}

/// The colours of the points of a waterfall: what rises, what falls and what
/// is a total.
fn steps(plan: &Plan, c: &PlanNewChart, values: &ChartRange) -> Vec<(usize, Color)> {
    let count = (values.range.area() as u32).min(MAX_NAMED);
    let color = |n: u32| {
        // The totals are in order.
        let which = if c.totals.binary_search(&n).is_ok() {
            2
        } else if number(plan, point(values, n))? < 0.0 {
            1
        } else {
            0
        };
        Some((n as usize, *c.colors.get(which)?))
    };
    (0..count).filter_map(color).collect()
}

/// The colours of the parts on the first level. Excel counts the parts of all
/// levels as they come: each before those it is made of.
fn parts(plan: &Plan, c: &PlanNewChart, cats: &ChartRange, lying: bool) -> Vec<(usize, Color)> {
    let r = cats.range;
    let (count, levels) = match lying {
        true => (r.cols(), r.rows()),
        false => (r.rows(), r.cols()),
    };
    // By the part above and the name, the number of the part.
    let mut known: HashMap<(usize, String), usize> = HashMap::new();
    let mut children: Vec<Vec<usize>> = vec![Vec::new()];
    let mut above: Vec<String> = vec![String::new(); levels as usize];
    for n in 0..count.min(MAX_NAMED) {
        let mut at = 0;
        for level in 0..levels {
            let cell = match lying {
                true => (cats.sheet, r.r1 + level, r.c1 + n),
                false => (cats.sheet, r.r1 + n, r.c1 + level),
            };
            let mut name = shown(plan, cell);
            let l = level as usize;
            // An empty cell means the one above, but at the end nothing.
            if name.is_empty() && level + 1 < levels {
                name.clone_from(&above[l]);
            } else if name != above[l] {
                above[l].clone_from(&name);
                above[l + 1..].iter_mut().for_each(String::clear);
            }
            if name.is_empty() {
                break;
            }
            let next = children.len();
            let id = *known.entry((at, name)).or_insert(next);
            if id == next {
                children[at].push(id);
                children.push(Vec::new());
            }
            at = id;
        }
    }
    let mut out = Vec::new();
    let mut place = 0;
    for (i, top) in children[0].iter().enumerate() {
        out.push((place, c.colors[i % c.colors.len()]));
        let mut open = vec![*top];
        while let Some(p) = open.pop() {
            place += 1;
            open.extend(&children[p]);
        }
    }
    out
}

fn axis(
    plan: &Plan,
    a: &Axis,
    id: u32,
    scaling: &str,
    lines: bool,
    labels: bool,
    more: &str,
) -> String {
    let hidden = if a.hidden { " hidden=\"1\"" } else { "" };
    let mut out = format!("<cx:axis id=\"{id}\"{hidden}>{scaling}");
    if let Some(t) = a.title.as_deref().filter(|t| !t.is_empty()) {
        out.push_str(&format!("<cx:title>{}</cx:title>", said(t)));
    }
    out.push_str(more);
    if a.gridlines.unwrap_or(lines) {
        out.push_str("<cx:majorGridlines/>");
    }
    if labels {
        out.push_str("<cx:tickLabels/>");
    }
    if let Some(f) = &a.format {
        out.push_str(&format(plan, f));
    }
    out.push_str("</cx:axis>");
    out
}

fn format(plan: &Plan, code: &str) -> String {
    format!(
        "<cx:numFmt formatCode=\"{}\" sourceLinked=\"0\"/>",
        escape_attr(&localized(&as_stored(code), &plan.fmt.locale))
    )
}

/// A format code with the signs of a language: in charts of these kinds Excel
/// reads them as a person types them, not as everywhere else in a file.
fn localized(code: &str, l: &crate::numfmt::Locale) -> String {
    let mut out = String::with_capacity(code.len());
    let mut chars = code.chars();
    while let Some(c) = chars.next() {
        match c {
            '.' => out.push_str(l.decimal),
            ',' => out.push_str(l.group),
            '\\' | '_' | '*' => {
                out.push(c);
                out.extend(chars.next());
            }
            '"' | '[' => {
                out.push(c);
                let end = if c == '"' { '"' } else { ']' };
                for c in chars.by_ref() {
                    out.push(c);
                    if c == end {
                        break;
                    }
                }
            }
            c => out.push(c),
        }
    }
    out
}

fn said(text: &str) -> String {
    format!(
        "<cx:tx><cx:txData><cx:v>{}</cx:v></cx:txData></cx:tx>",
        escape_text(&coded(text))
    )
}

fn on(b: bool) -> char {
    if b { '1' } else { '0' }
}

/// The part of a chart.
fn chart(plan: &Plan, c: &PlanNewChart, n: usize) -> String {
    use ChartKind as K;
    let tree = matches!(c.kind, K::Treemap | K::Sunburst);
    let mut data = String::new();
    let mut series = String::new();
    for (i, s) in c.series.iter().enumerate() {
        let lying = s.values.range.cols() > 1 && s.values.range.rows() == 1;
        let dir = if lying { " dir=\"row\"" } else { "" };
        data.push_str(&format!("<cx:data id=\"{i}\">"));
        if let Some(cats) = &s.categories {
            data.push_str(&format!(
                "<cx:strDim type=\"cat\"><cx:f{dir}>{}</cx:f></cx:strDim>",
                formula(plan, cats)
            ));
        }
        data.push_str(&format!(
            "<cx:numDim type=\"{}\"><cx:f{dir}>{}</cx:f></cx:numDim></cx:data>",
            if tree { "size" } else { "val" },
            formula(plan, &s.values)
        ));
        let layout = match c.kind {
            K::Waterfall => "waterfall",
            K::Treemap => "treemap",
            K::Sunburst => "sunburst",
            K::BoxPlot => "boxWhisker",
            K::Funnel => "funnel",
            _ => "clusteredColumn",
        };
        // The same chart gets the same mark each time.
        let mark = |k: usize| format!("{{4E455752-0000-4000-8000-{n:06X}{k:06X}}}");
        series.push_str(&format!(
            "<cx:series layoutId=\"{layout}\" uniqueId=\"{}\">",
            mark(i)
        ));
        match &s.name {
            Some(SeriesName::Text(t)) => series.push_str(&said(t)),
            Some(SeriesName::Cell(r)) => {
                let text = shown(plan, (r.sheet, r.range.r1, r.range.c1));
                series.push_str(&format!(
                    "<cx:tx><cx:txData><cx:f>{}</cx:f><cx:v>{}</cx:v></cx:txData></cx:tx>",
                    formula(plan, r),
                    escape_text(&coded(&text))
                ));
            }
            None => {}
        }
        let own = s.color.or_else(|| match c.kind {
            K::Waterfall | K::Treemap | K::Sunburst => None,
            _ if c.colors.is_empty() => None,
            _ => Some(c.colors[i % c.colors.len()]),
        });
        if let Some(color) = own {
            series.push_str(&format!("<cx:spPr>{}</cx:spPr>", fill(color)));
        }
        if !c.colors.is_empty() && s.color.is_none() {
            match (c.kind, &s.categories) {
                (K::Waterfall, _) => series.push_str(&colored(&steps(plan, c, &s.values))),
                (K::Treemap | K::Sunburst, Some(cats)) => {
                    series.push_str(&colored(&parts(plan, c, cats, lying)));
                }
                _ => {}
            }
        }
        if let Some(l) = &c.labels {
            let place = match l.position.as_deref() {
                Some("center") => " pos=\"ctr\"",
                Some("inside-end") => " pos=\"inEnd\"",
                Some("inside-base") => " pos=\"inBase\"",
                Some("outside-end") => " pos=\"outEnd\"",
                Some("left") => " pos=\"l\"",
                Some("right") => " pos=\"r\"",
                Some("above") => " pos=\"t\"",
                Some("below") => " pos=\"b\"",
                _ => match c.kind {
                    K::Treemap => " pos=\"inEnd\"",
                    K::Sunburst => " pos=\"ctr\"",
                    K::Waterfall | K::Histogram | K::Pareto => " pos=\"outEnd\"",
                    K::BoxPlot => " pos=\"r\"",
                    _ => "",
                },
            };
            series.push_str(&format!(
                "<cx:dataLabels{place}>{}{}<cx:visibility seriesName=\"{}\" categoryName=\"{}\" value=\"{}\"/>{}</cx:dataLabels>",
                l.format.as_deref().map(|f| format(plan, f)).unwrap_or_default(),
                if tree { on_parts(c) } else { String::new() },
                on(l.series),
                on(l.category),
                on(l.value),
                if [l.series, l.category, l.value].iter().filter(|b| **b).count() > 1 {
                    "<cx:separator>, </cx:separator>"
                } else {
                    ""
                }
            ));
        }
        series.push_str(&format!("<cx:dataId val=\"{i}\"/>"));
        series.push_str(&layout_of(c, s.categories.is_some()));
        if c.kind == K::Pareto {
            series.push_str(&format!(
                "<cx:axisId val=\"1\"/></cx:series><cx:series layoutId=\"paretoLine\" ownerIdx=\"{i}\" uniqueId=\"{}\"><cx:axisId val=\"2\"/>",
                mark(i + 1000)
            ));
        }
        series.push_str("</cx:series>");
    }
    let mut out = format!(
        "{HEAD}<cx:chartSpace xmlns:a=\"{A}\" xmlns:r=\"{R}\" xmlns:cx=\"{CX}\"><cx:chartData>{data}</cx:chartData><cx:chart>"
    );
    if let Some(t) = &c.title {
        out.push_str(&format!(
            "<cx:title pos=\"t\" align=\"ctr\" overlay=\"0\">{}<cx:txPr><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:defRPr sz=\"1800\" b=\"1\"/></a:pPr><a:r><a:rPr lang=\"en-US\" sz=\"1800\" b=\"1\"/><a:t>{}</a:t></a:r></a:p></cx:txPr></cx:title>",
            said(t),
            escape_text(&coded(t))
        ));
    }
    out.push_str(&format!(
        "<cx:plotArea><cx:plotAreaRegion>{series}</cx:plotAreaRegion>"
    ));
    if !tree {
        let gap = c.gap.map_or(
            match c.kind {
                K::Histogram | K::Pareto => 0.0,
                K::Funnel => 0.06,
                K::BoxPlot => 1.0,
                _ => 0.5,
            },
            |g| f64::from(g) / 100.0,
        );
        // Boxes without categories stand over a lonely 1 otherwise.
        let named = c.kind != K::BoxPlot || c.series.iter().any(|s| s.categories.is_some());
        let scaling = format!("<cx:catScaling gapWidth=\"{}\"/>", number_text(gap));
        out.push_str(&axis(plan, &c.x_axis, 0, &scaling, false, named, ""));
    }
    if matches!(c.kind, K::Waterfall | K::Histogram | K::Pareto | K::BoxPlot) {
        let y = &c.y_axis;
        let mut scaling = "<cx:valScaling".to_owned();
        for (word, v) in [("max", y.max), ("min", y.min), ("majorUnit", y.step)] {
            if let Some(v) = v {
                scaling.push_str(&format!(" {word}=\"{}\"", number_text(v)));
            }
        }
        scaling.push_str("/>");
        out.push_str(&axis(plan, y, 1, &scaling, true, true, ""));
    }
    if c.kind == K::Pareto {
        let share = Axis {
            hidden: c.y_axis.hidden,
            ..Axis::default()
        };
        out.push_str(&axis(
            plan,
            &share,
            2,
            "<cx:valScaling max=\"1\" min=\"0\"/>",
            false,
            true,
            "<cx:units unit=\"percentage\"/>",
        ));
    }
    out.push_str("</cx:plotArea>");
    let place = match c.legend {
        LegendPosition::None => None,
        LegendPosition::Right => Some(("r", "ctr")),
        LegendPosition::Left => Some(("l", "ctr")),
        LegendPosition::Top => Some(("t", "ctr")),
        LegendPosition::Bottom => Some(("b", "ctr")),
        LegendPosition::TopRight => Some(("r", "min")),
    };
    if let Some((pos, align)) = place {
        out.push_str(&format!(
            "<cx:legend pos=\"{pos}\" align=\"{align}\" overlay=\"0\"/>"
        ));
    }
    // Without this the lines of the sheet shine through.
    out.push_str("</cx:chart><cx:spPr><a:solidFill><a:schemeClr val=\"bg1\"/></a:solidFill><a:ln w=\"9525\"><a:solidFill><a:schemeClr val=\"tx1\"><a:lumMod val=\"50000\"/><a:lumOff val=\"50000\"/></a:schemeClr></a:solidFill></a:ln></cx:spPr></cx:chartSpace>");
    out
}

/// What is special about a kind.
fn layout_of(c: &PlanNewChart, categories: bool) -> String {
    use ChartKind as K;
    let inner = match c.kind {
        K::Waterfall => {
            let mut out = String::new();
            if !c.connectors {
                out.push_str("<cx:visibility connectorLines=\"0\"/>");
            }
            out.push_str("<cx:subtotals>");
            for t in &c.totals {
                out.push_str(&format!("<cx:idx val=\"{t}\"/>"));
            }
            out.push_str("</cx:subtotals>");
            out
        }
        K::Treemap => {
            let how = match c.headings {
                Headings::Banner => "banner",
                Headings::Overlapping => "overlapping",
                Headings::None => "none",
            };
            format!("<cx:parentLabelLayout val=\"{how}\"/>")
        }
        K::Pareto if categories => "<cx:aggregation/>".to_owned(),
        K::Histogram | K::Pareto => {
            let mut ends = String::new();
            for (word, v) in [("underflow", c.underflow), ("overflow", c.overflow)] {
                if let Some(v) = v {
                    ends.push_str(&format!(" {word}=\"{}\"", number_text(v)));
                }
            }
            let size = match (c.bins, c.bin_width) {
                (Some(n), _) => format!("<cx:binCount val=\"{n}\"/>"),
                (_, Some(w)) => format!("<cx:binSize val=\"{}\"/>", number_text(w)),
                _ => String::new(),
            };
            format!("<cx:binning intervalClosed=\"r\"{ends}>{size}</cx:binning>")
        }
        K::BoxPlot => format!(
            "<cx:visibility meanLine=\"{}\" meanMarker=\"{}\" nonoutliers=\"{}\" outliers=\"{}\"/><cx:statistics quartileMethod=\"{}\"/>",
            on(c.mean_line),
            on(c.mean),
            on(c.inner_points),
            on(c.outliers),
            match c.quartiles {
                Quartiles::Exclusive => "exclusive",
                Quartiles::Inclusive => "inclusive",
            }
        ),
        _ => return String::new(),
    };
    format!("<cx:layoutPr>{inner}</cx:layoutPr>")
}

/// What a style says something about, in the order it has to.
const STYLED: [&str; 31] = [
    "axisTitle",
    "categoryAxis",
    "chartArea",
    "dataLabel",
    "dataLabelCallout",
    "dataPoint",
    "dataPoint3D",
    "dataPointLine",
    "dataPointMarker",
    "dataPointMarkerLayout",
    "dataPointWireframe",
    "dataTable",
    "downBar",
    "dropLine",
    "errorBar",
    "floor",
    "gridlineMajor",
    "gridlineMinor",
    "hiLoLine",
    "leaderLine",
    "legend",
    "plotArea",
    "plotArea3D",
    "seriesAxis",
    "seriesLine",
    "title",
    "trendline",
    "trendlineLabel",
    "upBar",
    "valueAxis",
    "wall",
];

/// The writing on the parts of a treemap or a sunburst: white, or dark if most
/// of the colours given for them are light.
fn on_parts(c: &PlanNewChart) -> String {
    let light = |c: &&Color| match c {
        Color::Rgb(r, g, b) => {
            299 * u32::from(*r) + 587 * u32::from(*g) + 114 * u32::from(*b) > 160_000
        }
        Color::Theme(ThemeColor::Background | ThemeColor::Background2, shade) => *shade < 4,
        Color::Theme(_, shade) => matches!(shade, 1 | 2),
        Color::Tint(ThemeColor::Background | ThemeColor::Background2, share) => *share > -50_000,
        Color::Tint(_, share) => *share >= 50_000,
    };
    let dark = c.colors.iter().filter(light).count() * 2 > c.colors.len();
    let color = if dark { "tx1" } else { "bg1" };
    format!(
        "<cx:txPr><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:defRPr><a:solidFill><a:schemeClr val=\"{color}\"/></a:solidFill></a:defRPr></a:pPr><a:endParaRPr lang=\"en-US\"><a:solidFill><a:schemeClr val=\"{color}\"/></a:solidFill></a:endParaRPr></a:p></cx:txPr>"
    )
}

/// A style without which Excel calls the file damaged. It gives points the
/// colours in turn, and lines a look.
fn style(c: &PlanNewChart) -> String {
    let mut out = format!("{HEAD}<cs:chartStyle xmlns:cs=\"{STYLE}\" xmlns:a=\"{A}\" id=\"201\">");
    for what in STYLED {
        if what == "dataPointMarkerLayout" {
            out.push_str("<cs:dataPointMarkerLayout symbol=\"circle\" size=\"5\"/>");
            continue;
        }
        let auto = "<cs:styleClr val=\"auto\"/>";
        let (line, of, look) = match what {
            // The lines between the columns of a waterfall.
            "dataPointLine" if c.kind == ChartKind::Waterfall => (
                "",
                "",
                "<cs:spPr><a:ln w=\"9525\"><a:solidFill><a:schemeClr val=\"tx1\"><a:lumMod val=\"50000\"/><a:lumOff val=\"50000\"/></a:schemeClr></a:solidFill></a:ln></cs:spPr>",
            ),
            "dataPointLine" => (
                auto,
                "",
                "<cs:spPr><a:ln w=\"28575\" cap=\"rnd\"><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill><a:round/></a:ln></cs:spPr>",
            ),
            // The line in the middle of a box and the mean need to be seen.
            _ if what.starts_with("dataPoint") && c.kind == ChartKind::BoxPlot => (
                "",
                auto,
                "<cs:spPr><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill><a:ln w=\"9525\"><a:solidFill><a:schemeClr val=\"tx1\"><a:lumMod val=\"75000\"/><a:lumOff val=\"25000\"/></a:schemeClr></a:solidFill></a:ln></cs:spPr>",
            ),
            _ if what.starts_with("dataPoint") => (
                "",
                auto,
                "<cs:spPr><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></cs:spPr>",
            ),
            "gridlineMajor" | "categoryAxis" => (
                "",
                "",
                "<cs:spPr><a:ln w=\"9525\"><a:solidFill><a:schemeClr val=\"tx1\"><a:lumMod val=\"15000\"/><a:lumOff val=\"85000\"/></a:schemeClr></a:solidFill></a:ln></cs:spPr>",
            ),
            _ => ("", "", ""),
        };
        let of =
            format!("<cs:lnRef idx=\"0\">{line}</cs:lnRef><cs:fillRef idx=\"0\">{of}</cs:fillRef>");
        out.push_str(&format!(
            "<cs:{what}>{of}<cs:effectRef idx=\"0\"/><cs:fontRef idx=\"minor\"/>{look}</cs:{what}>"
        ));
    }
    out.push_str("</cs:chartStyle>");
    out
}

/// The colours a style gives in turn. Legends take theirs from here.
fn colors(c: &PlanNewChart) -> String {
    let usual = (1..=6u8).map(|n| Color::Theme(ThemeColor::Accent(n), 0));
    let own = |(i, usual)| c.colors.get(i).copied().unwrap_or(usual);
    let all: String = usual.enumerate().map(own).map(tint).collect();
    format!(
        "{HEAD}<cs:colorStyle xmlns:cs=\"{STYLE}\" xmlns:a=\"{A}\" meth=\"cycle\" id=\"10\">{all}<cs:variation/></cs:colorStyle>"
    )
}

/// Puts the charts of a sheet into the file. `n` is the number of the last
/// one written, `drawing` the part of the sheet that shows them.
pub(super) fn put(
    plan: &Plan,
    charts: &[&PlanNewChart],
    n: usize,
    drawing: &str,
    pkg: &mut Package<'_>,
) -> Result<(), String> {
    let mut types = String::new();
    let mut links = String::new();
    for (i, c) in charts.iter().enumerate() {
        let n = n + i + 1;
        pkg.write(
            &format!("xl/charts/chartEx{n}.xml"),
            chart(plan, c, n).into_bytes(),
        );
        pkg.write(
            &format!("xl/charts/_rels/chartEx{n}.xml.rels"),
            format!(
                "{HEAD}<Relationships xmlns=\"{RELATIONS}\"><Relationship Id=\"rId1\" Type=\"http://schemas.microsoft.com/office/2011/relationships/chartStyle\" Target=\"style{n}.xml\"/><Relationship Id=\"rId2\" Type=\"http://schemas.microsoft.com/office/2011/relationships/chartColorStyle\" Target=\"colors{n}.xml\"/></Relationships>"
            )
            .into_bytes(),
        );
        pkg.write(&format!("xl/charts/style{n}.xml"), style(c).into_bytes());
        pkg.write(&format!("xl/charts/colors{n}.xml"), colors(c).into_bytes());
        for (part, kind) in [
            ("chartEx", "chartex"),
            ("style", "chartstyle"),
            ("colors", "chartcolorstyle"),
        ] {
            types.push_str(&format!(
                "<Override PartName=\"/xl/charts/{part}{n}.xml\" ContentType=\"application/vnd.ms-office.{kind}+xml\"/>"
            ));
        }
        links.push_str(&format!(
            "<Relationship Id=\"rIdNewer{n}\" Type=\"http://schemas.microsoft.com/office/2014/relationships/chartEx\" Target=\"../charts/chartEx{n}.xml\"/>"
        ));
    }
    let rels = rels_of(drawing);
    let xml = match pkg.has(&rels) {
        true => pkg.read_text(&rels)?,
        false => format!("{HEAD}<Relationships xmlns=\"{RELATIONS}\"></Relationships>"),
    };
    pkg.write(&rels, before_end(&xml, &links)?.into_bytes());
    let part = "[Content_Types].xml";
    let xml = before_end(&pkg.read_text(part)?, &types)?;
    pkg.write(part, xml.into_bytes());
    Ok(())
}
