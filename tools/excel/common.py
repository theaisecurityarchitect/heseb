"""What ask.py and keep.py share: reading the first sheet of a workbook."""
import json
import os
import re
import xml.etree.ElementTree as ET
import zipfile

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
HESEB = os.path.join(ROOT, "target/debug/heseb")
OUT = os.path.join(ROOT, "target/excel-probe/o/")
# Rows between two formulas, so that results have room to spill.
BAND = int(os.environ.get("BAND", "40"))
NS = "{http://schemas.openxmlformats.org/spreadsheetml/2006/main}"
# Labels that Excel writes in its own language, here from German.
WORDS = {
    "Gesamt": "Total", "Gesamtergebnis": "Grand Total", "SUMME": "SUM",
    "ANZAHL": "COUNT", "ANZAHL2": "COUNTA", "MITTELWERT": "AVERAGE",
    "PRODUKT": "PRODUCT", "MODUS.EINF": "MODE.SNGL", "STABW.S": "STDEV.S",
    "PROZENTVON": "PERCENTOF", "BENUTZERDEFINIERT": "CUSTOM",
    "BENUTZERDEFINIERT1": "CUSTOM1", "BENUTZERDEFINIERT2": "CUSTOM2",
}
STARTS = {"Zeilenfeld ": "Row Field ", "Spaltenfeld ": "Column Field ", "Wert ": "Value "}


def english(v):
    if not isinstance(v, str):
        return v
    for a, b in STARTS.items():
        v = v.replace(a, b)
    v = v.replace("WAHR", "TRUE").replace("FALSCH", "FALSE")
    return WORDS.get(v, v)


def formulas(path):
    with open(path) as f:
        return [l.rstrip("\n") for l in f if l.strip() and not l.startswith("# ")]


def grid(path):
    """The values of the first sheet, by row and column from 1. Errors are
    pairs of "E" and the error."""
    z = zipfile.ZipFile(path)
    shared = []
    if "xl/sharedStrings.xml" in z.namelist():
        for si in ET.fromstring(z.read("xl/sharedStrings.xml")).iter(NS + "si"):
            shared.append("".join(t.text or "" for t in si.iter(NS + "t")))
    cells = {}
    for c in ET.fromstring(z.read("xl/worksheets/sheet1.xml")).iter(NS + "c"):
        v, t = c.find(NS + "v"), c.get("t", "n")
        if v is None:
            continue
        x = v.text or ""
        x = (shared[int(x)] if t == "s" else x if t == "str" else ("E", x) if t == "e"
             else x == "1" if t == "b" else float(x))
        m = re.match(r"([A-Z]+)(\d+)", c.get("r"))
        k = 0
        for ch in m[1]:
            k = k * 26 + ord(ch) - 64
        cells[(int(m[2]), k)] = x
    return cells


def block(cells, i):
    """The cells that the formula with this number filled."""
    first = i * BAND + 1
    # Empty texts at the edges are kept by Excel and not by Heseb.
    q = {k: v for k, v in cells.items()
         if first <= k[0] < first + BAND and (v != "" or k == (first, 1))}
    if not q:
        return []
    rows = max(k[0] for k in q) - i * BAND
    cols = max(k[1] for k in q)
    return [[q.get((i * BAND + r, c)) for c in range(1, cols + 1)] for r in range(1, rows + 1)]


def signs(v):
    """A text with the point and the comma changed: the Excel that is asked may
    write numbers in the German way."""
    return v.translate(str.maketrans(",.;", ".,,")) if isinstance(v, str) else v


def same(x, y, tolerance=1e-9):
    if len(x) != len(y):
        return False
    for p, q in zip(x, y):
        if len(p) != len(q):
            return False
        for s, t in zip(p, q):
            if type(s) == float and type(t) == float:
                if abs(s - t) > tolerance * max(abs(s), abs(t), 1e-300) and abs(s - t) > tolerance / 1000:
                    return False
            elif s != t and signs(s) != t and s != signs(t) and not (s in (None, "") and t in (None, "")):
                return False
    return True


def show(v):
    if v is None:
        return "\u2205"
    if isinstance(v, tuple):
        return v[1]
    return json.dumps(v, ensure_ascii=False) if isinstance(v, (str, bool)) else repr(v)


def lines(b):
    return " ; ".join(" | ".join(show(v) for v in r) for r in b)


def word(v):
    """A value as the files in tests/excel write it."""
    if v is None:
        return ""
    if isinstance(v, tuple):
        return v[1]
    if isinstance(v, (str, bool)):
        return json.dumps(v, ensure_ascii=False)
    return repr(int(v)) if v == int(v) and abs(v) < 1e15 else "%.12g" % v
