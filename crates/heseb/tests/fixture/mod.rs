//! A workbook written by hand in the way Excel writes its files: shared
//! texts, formulas that cells share, a list with the order of calculation,
//! a defined name, a text box, a header, and a part no reader knows.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};

use zip::write::SimpleFileOptions;

pub const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
pub const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
pub const PKG_REL: &str = "http://schemas.openxmlformats.org/package/2006/relationships";

pub const UNKNOWN_PART: &[u8] = b"\x00\x01binary \xff\xfe stays as it is\r\n";

pub fn zip_of(parts: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in parts {
        out.start_file(name.as_str(), SimpleFileOptions::default())
            .expect("start");
        out.write_all(data).expect("write");
    }
    out.finish().expect("finish").into_inner()
}

pub fn unzip(bytes: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).expect("a zip file");
    let mut out = BTreeMap::new();
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).expect("a part");
        let name = f.name().expect("a name").into_owned();
        let mut data = Vec::new();
        f.read_to_end(&mut data).expect("its content");
        out.insert(name, data);
    }
    out
}

pub fn text(parts: &BTreeMap<String, Vec<u8>>, name: &str) -> String {
    String::from_utf8(
        parts
            .get(name)
            .unwrap_or_else(|| panic!("no part {name}"))
            .clone(),
    )
    .expect("text")
}

/// The whole `<c>` element of a cell.
pub fn cell<'a>(sheet: &'a str, at: &str) -> &'a str {
    let start = sheet
        .find(&format!("<c r=\"{at}\""))
        .unwrap_or_else(|| panic!("no cell {at}"));
    let rest = &sheet[start..];
    let tag_end = rest.find('>').expect("a tag");
    if rest[..tag_end].ends_with('/') {
        &rest[..=tag_end]
    } else {
        &rest[..rest.find("</c>").expect("an end") + 4]
    }
}

pub const SHEET1: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" mc:Ignorable="x14ac" xmlns:x14ac="http://schemas.microsoft.com/office/spreadsheetml/2009/9/ac"><dimension ref="A1:E13"/><sheetViews><sheetView tabSelected="1" workbookViewId="0"/></sheetViews><sheetFormatPr defaultRowHeight="15" x14ac:dyDescent="0.25"/><cols><col min="1" max="1" width="28" customWidth="1"/></cols><sheetData><row r="1" spans="1:5" x14ac:dyDescent="0.25"><c r="A1" s="1" t="s"><v>0</v></c><c r="B1" s="1" t="s"><v>1</v></c></row><row r="2" spans="1:5"><c r="A2" t="s"><v>2</v></c><c r="B2" t="s"><v>3</v></c><c r="C2" t="s"><v>4</v></c><c r="D2" t="s"><v>5</v></c></row><row r="3" spans="1:5"><c r="A3" t="s"><v>6</v></c><c r="B3"><v>10</v></c><c r="C3"><v>2.5</v></c><c r="D3"><f t="shared" ref="D3:D5" si="0">B3*C3</f><v>25</v></c></row><row r="4" spans="1:5"><c r="A4" t="s"><v>7</v></c><c r="B4"><v>2</v></c><c r="C4"><v>30</v></c><c r="D4"><f t="shared" si="0"/><v>60</v></c></row><row r="5" spans="1:5"><c r="A5" t="s"><v>8</v></c><c r="B5"><v>5</v></c><c r="C5"><v>1.2</v></c><c r="D5"><f t="shared" si="0"/><v>6</v></c></row><row r="6" spans="1:5"><c r="A6" t="s"><v>9</v></c><c r="D6" s="1"><f>SUM(D3:D5)</f><v>91</v></c></row><row r="7" spans="1:5"><c r="A7" t="s"><v>10</v></c><c r="D7"><f>D6*TaxRate</f><v>17.29</v></c></row><row r="8" spans="1:5"><c r="A8" t="s"><v>11</v></c><c r="D8"><f>D6+D7</f><v>108.29</v></c></row><row r="9" spans="1:5"><c r="D9"><f>CUBEVALUE("a","b")</f><v>5</v></c><c r="E9"><f>CUBEVALUE("a",Data!B2)</f><v>8</v></c></row><row r="10" spans="1:5"><c r="A10" t="str"><f>A3&amp;"!"</f><v>Paper!</v></c><c r="D10"><f>CUBEVALUE("a",D8)</f><v>5</v></c></row><row r="11" spans="1:5"><c r="D11"><f>D10+1</f><v>6</v></c></row><row r="12" spans="1:5"><c r="D12"><f>B3+1</f><v>999</v></c></row><row r="13" spans="1:5"><c r="D13"><f>D12*2</f><v>1998</v></c><c r="E13"><f>E9*2</f><v>16</v></c></row></sheetData><mergeCells count="1"><mergeCell ref="A12:B13"/></mergeCells><pageMargins left="0.7" right="0.7" top="0.75" bottom="0.75" header="0.3" footer="0.3"/><headerFooter><oddHeader>&amp;L{{customer}}&amp;R&amp;P</oddHeader></headerFooter><drawing r:id="rId1"/></worksheet>"#;

pub const SHEET2: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><dimension ref="A1:B2"/><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>Tax rate</t></is></c><c r="B1"><v>0.19</v></c></row><row r="2"><c r="B2"><v>7</v></c></row></sheetData></worksheet>"#;

pub const STRINGS: &[&str] = &[
    "Invoice for {{customer}}",
    "{{date}}",
    "Item",
    "Qty",
    "Price",
    "Total",
    "Paper",
    "Ink",
    "Pens",
    "Net",
    "Tax",
    "Gross",
];

pub const DRAWING: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<xdr:wsDr xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><xdr:twoCellAnchor><xdr:from><xdr:col>5</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>1</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from><xdr:to><xdr:col>8</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>5</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:to><xdr:sp macro="" textlink=""><xdr:nvSpPr><xdr:cNvPr id="2" name="TextBox 1"/><xdr:cNvSpPr txBox="1"/></xdr:nvSpPr><xdr:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="100" cy="100"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></xdr:spPr><xdr:txBody><a:bodyPr/><a:p><a:r><a:t>Dear {{customer}}, thank you.</a:t></a:r></a:p></xdr:txBody></xdr:sp><xdr:clientData/></xdr:twoCellAnchor></xdr:wsDr>"#;

pub const STYLES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><fonts count="2"><font><sz val="11"/><name val="Calibri"/></font><font><b/><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="2"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/><xf numFmtId="0" fontId="1" fillId="0" borderId="0" xfId="0" applyFont="1"><alignment horizontal="left"/></xf></cellXfs><cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles></styleSheet>"#;

/// The parts of the workbook. `kind` is the content type of the workbook
/// part, `sheet1` the first sheet.
pub fn excel_parts(kind: &str, sheet1: &str) -> Vec<(String, Vec<u8>)> {
    let mut strings = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<sst xmlns=\"{MAIN}\" count=\"{n}\" uniqueCount=\"{n}\">",
        n = STRINGS.len()
    );
    for s in STRINGS {
        strings.push_str(&format!("<si><t>{s}</t></si>"));
    }
    strings.push_str("</sst>");
    let types = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="bin" ContentType="application/octet-stream"/><Override PartName="/xl/workbook.xml" ContentType="{kind}"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/worksheets/sheet2.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/><Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/><Override PartName="/xl/calcChain.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.calcChain+xml"/><Override PartName="/xl/drawings/drawing1.xml" ContentType="application/vnd.openxmlformats-officedocument.drawing+xml"/></Types>"#
    );
    let root_rels = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="{PKG_REL}"><Relationship Id="rId1" Type="{REL}/officeDocument" Target="xl/workbook.xml"/></Relationships>"#
    );
    let workbook = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="{MAIN}" xmlns:r="{REL}"><workbookPr defaultThemeVersion="166925"/><bookViews><workbookView xWindow="0" yWindow="0" windowWidth="20000" windowHeight="12000"/></bookViews><sheets><sheet name="Invoice" sheetId="1" r:id="rId1"/><sheet name="Data" sheetId="2" r:id="rId2"/></sheets><definedNames><definedName name="TaxRate">Data!$B$1</definedName></definedNames><calcPr calcId="191029"/></workbook>"#
    );
    let book_rels = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="{PKG_REL}"><Relationship Id="rId1" Type="{REL}/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="{REL}/worksheet" Target="worksheets/sheet2.xml"/><Relationship Id="rId3" Type="{REL}/styles" Target="styles.xml"/><Relationship Id="rId4" Type="{REL}/sharedStrings" Target="sharedStrings.xml"/><Relationship Id="rId5" Type="{REL}/calcChain" Target="calcChain.xml"/></Relationships>"#
    );
    let sheet_rels = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="{PKG_REL}"><Relationship Id="rId1" Type="{REL}/drawing" Target="../drawings/drawing1.xml"/></Relationships>"#
    );
    let chain = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<calcChain xmlns="{MAIN}"><c r="D3" i="1"/><c r="D4" i="1"/><c r="D5" i="1"/><c r="D6" i="1"/><c r="D7" i="1"/><c r="D8" i="1"/></calcChain>"#
    );
    vec![
        ("[Content_Types].xml".into(), types.into_bytes()),
        ("_rels/.rels".into(), root_rels.into_bytes()),
        ("xl/workbook.xml".into(), workbook.into_bytes()),
        ("xl/_rels/workbook.xml.rels".into(), book_rels.into_bytes()),
        (
            "xl/worksheets/sheet1.xml".into(),
            sheet1.as_bytes().to_vec(),
        ),
        (
            "xl/worksheets/_rels/sheet1.xml.rels".into(),
            sheet_rels.into_bytes(),
        ),
        (
            "xl/worksheets/sheet2.xml".into(),
            SHEET2.as_bytes().to_vec(),
        ),
        ("xl/styles.xml".into(), STYLES.as_bytes().to_vec()),
        ("xl/sharedStrings.xml".into(), strings.into_bytes()),
        ("xl/calcChain.xml".into(), chain.into_bytes()),
        (
            "xl/drawings/drawing1.xml".into(),
            DRAWING.as_bytes().to_vec(),
        ),
        ("customData/item1.bin".into(), UNKNOWN_PART.to_vec()),
    ]
}

pub const CT_BOOK: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml";
pub const CT_TEMPLATE: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.template.main+xml";

/// The workbook.
pub fn excel_book() -> Vec<u8> {
    zip_of(&excel_parts(CT_BOOK, SHEET1))
}

/// A sheet with a table of orders.
pub const ORDERS: &str = r##"<row r="1"><c r="A1" t="inlineStr"><is><t>Orders</t></is></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>Item</t></is></c><c r="B2" t="inlineStr"><is><t>Net</t></is></c><c r="C2" t="inlineStr"><is><t>Gross</t></is></c><c r="D2" t="inlineStr"><is><t>Sum</t></is></c></row><row r="3"><c r="A3" s="1" t="inlineStr"><is><t>Desk</t></is></c><c r="B3"><v>10</v></c><c r="C3"><f t="shared" ref="C3:C4" si="0">B3*2</f><v>20</v></c><c r="D3"><f>SUM(B$3:B3)</f><v>10</v></c><c r="F3"><f>SUM(B3:B4)</f><v>30</v></c></row><row r="4"><c r="A4" s="1" t="inlineStr"><is><t>Chair</t></is></c><c r="B4"><v>20</v></c><c r="C4"><f t="shared" si="0"/><v>40</v></c><c r="D4"><f>SUM(B$3:B4)</f><v>30</v></c><c r="F4"><f>B5*2</f><v>60</v></c><c r="G4"><f>B4</f><v>20</v></c></row><row r="5"><c r="A5" t="inlineStr"><is><t>All</t></is></c><c r="B5" s="1"><f>SUBTOTAL(109,Orders[Net])</f><v>30</v></c><c r="C5"><f>SUM(C3:C4)</f><v>60</v></c><c r="F5"><f>ROWS(Orders[Net])</f><v>2</v></c></row><row r="9"><c r="A9" t="inlineStr"><is><t>below</t></is></c></row>"##;

pub const ORDERS_TABLE: &str = r##"<table xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" id="1" name="Orders" displayName="Orders" ref="A2:D5" totalsRowCount="1"><autoFilter ref="A2:D4"/><sortState ref="A3:D4"><sortCondition ref="B3:B4"/></sortState><tableColumns count="4"><tableColumn id="1" name="Item" totalsRowLabel="All"/><tableColumn id="2" name="Net" totalsRowFunction="sum"/><tableColumn id="3" name="Gross" totalsRowFunction="custom"><calculatedColumnFormula>B3*2</calculatedColumnFormula><totalsRowFormula>SUM(C3:C4)</totalsRowFormula></tableColumn><tableColumn id="4" name="Sum"/></tableColumns></table>"##;

pub const ORDERS_RULES: &str = r##"<conditionalFormatting sqref="B3:B4"><cfRule type="expression" priority="1"><formula>B3&gt;AVERAGE($B$3:$B$4)</formula></cfRule></conditionalFormatting><conditionalFormatting sqref="A3:G4"><cfRule type="expression" priority="2"><formula>$B3&gt;5</formula></cfRule></conditionalFormatting><conditionalFormatting sqref="B5:C5"><cfRule type="expression" priority="3"><formula>B5&gt;5</formula></cfRule></conditionalFormatting><dataValidations count="1"><dataValidation type="list" sqref="G9"><formula1>$A$3:$A$4</formula1></dataValidation></dataValidations><hyperlinks><hyperlink ref="A5" location="A1"/></hyperlinks>"##;

/// The workbook with a table on the second sheet.
pub fn with_table(rows: &str, table: &str, rules: &str) -> Vec<u8> {
    with_table_and(rows, table, rules, &[])
}

pub fn with_table_and(rows: &str, table: &str, rules: &str, more: &[(&str, &str)]) -> Vec<u8> {
    zip_of(&table_parts(rows, table, rules, more))
}

pub fn table_parts(
    rows: &str,
    table: &str,
    rules: &str,
    more: &[(&str, &str)],
) -> Vec<(String, Vec<u8>)> {
    let mut parts = excel_parts(CT_BOOK, SHEET1);
    for p in &mut parts {
        let text = String::from_utf8_lossy(&p.1).into_owned();
        match p.0.as_str() {
            "[Content_Types].xml" => {
                p.1 = text
                    .replace("</Types>", r#"<Override PartName="/xl/tables/table1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.table+xml"/></Types>"#)
                    .into_bytes();
            }
            "xl/worksheets/sheet2.xml" => {
                p.1 = format!(
                    r#"<worksheet xmlns="{}" xmlns:r="{}"><dimension ref="A1:G9"/><sheetData>{rows}</sheetData>{rules}<tableParts count="1"><tablePart r:id="rId1"/></tableParts></worksheet>"#,
                    MAIN, REL
                )
                .into_bytes();
            }
            "xl/workbook.xml" => {
                p.1 = text
                    .replace("</definedNames>", "<definedName name=\"Nets\">Data!$B$3:$B$4</definedName><definedName name=\"Total\">Data!$B$5</definedName><definedName name=\"_xlnm.Print_Area\" localSheetId=\"1\">Data!$A$1:$G$5</definedName></definedNames>")
                    .into_bytes();
            }
            _ => {}
        }
    }
    parts.push((
        "xl/worksheets/_rels/sheet2.xml.rels".into(),
        format!(
            r#"<Relationships xmlns="{}"><Relationship Id="rId1" Type="{}/table" Target="../tables/table1.xml"/><Relationship Id="rId2" Type="{}/comments" Target="../comments1.xml"/></Relationships>"#,
            PKG_REL, REL, REL
        )
        .into_bytes(),
    ));
    parts.push(("xl/tables/table1.xml".into(), table.as_bytes().to_vec()));
    for (name, content) in more {
        parts.push(((*name).into(), content.as_bytes().to_vec()));
    }
    parts
}
