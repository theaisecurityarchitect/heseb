"""Opens workbooks in Excel, lets it calculate and save them, and says which
cells hold something else afterwards.

    open.py FILE.xlsx...

With PIVOTS=1 all pivot tables are filled again first.

A file that Excel wants to repair shows a message and is never opened; the
script says so after a minute and a half."""
import os
import re
import shutil
import subprocess
import sys
import time
import xml.etree.ElementTree as ET
import zipfile

from ask import excel
from common import NS, OUT, same, show

REL = "{http://schemas.openxmlformats.org/officeDocument/2006/relationships}id"


def sheets(path):
    """The values of all sheets: the name of the sheet, then the cells."""
    z = zipfile.ZipFile(path)
    shared = []
    if "xl/sharedStrings.xml" in z.namelist():
        for si in ET.fromstring(z.read("xl/sharedStrings.xml")).iter(NS + "si"):
            shared.append("".join(t.text or "" for t in si.iter(NS + "t")))
    links = {r.get("Id"): r.get("Target") for r in ET.fromstring(z.read("xl/_rels/workbook.xml.rels"))}
    out = {}
    for s in ET.fromstring(z.read("xl/workbook.xml")).iter(NS + "sheet"):
        part = links[s.get(REL)]
        part = part.lstrip("/") if part.startswith("/") else "xl/" + part
        cells = out[s.get("name")] = {}
        for c in ET.fromstring(z.read(part)).iter(NS + "c"):
            v, t = c.find(NS + "v"), c.get("t", "n")
            if t == "inlineStr":
                cells[c.get("r")] = "".join(x.text or "" for x in c.iter(NS + "t"))
            elif v is not None:
                x = v.text or ""
                cells[c.get("r")] = (shared[int(x)] if t == "s" else x if t == "str" else ("E", x)
                                     if t == "e" else x == "1" if t == "b" else float(x))
            elif c.find(NS + "f") is not None:
                cells[c.get("r")] = None
    return out


def main():
    os.makedirs(OUT, exist_ok=True)
    for source in sys.argv[1:]:
        name = "open-" + re.sub(r"[^A-Za-z0-9.-]", "-", os.path.basename(source))
        path = OUT + name
        shutil.copy(source, path)
        ours = sheets(path)
        # "open" does nothing while the screen is locked; Excel's own word
        # works then too, for paths Excel may read already. A new path, or a
        # file it wants to repair, shows a message that keeps it waiting.
        try:
            subprocess.run(["osascript", "-e", 'tell application id "com.microsoft.Excel" to '
                            f'open workbook workbook file name (POSIX file "{path}" as text)'],
                           capture_output=True, timeout=int(os.environ.get("WAIT", "90")))
        except subprocess.TimeoutExpired:
            pass
        for _ in range(int(os.environ.get("WAIT", "90"))):
            time.sleep(1)
            if name in excel("return name of every workbook").stdout:
                break
        else:
            sys.exit(f"{source}: NOT OPEN, Excel may show a message")
        before = os.path.getmtime(path)
        if os.environ.get("PIVOTS"):
            # Excel does not always fill pivot tables when it opens a file.
            excel(f'set w to workbook "{name}"\nrepeat with i from 1 to count of worksheets of w\n'
                  'set s to worksheet i of w\nrepeat with k from 1 to count of pivot tables of s\n'
                  'refresh table (pivot table k of s)\nend repeat\nend repeat')
        saved = excel(f'set w to workbook "{name}"\ncalculate full rebuild\nsave w')
        excel(f'close workbook "{name}" saving no')
        if os.path.getmtime(path) == before:
            print("NOT SAVED", saved.stderr)
            continue
        theirs = sheets(path)
        if list(ours) != list(theirs):
            print("other sheets:", list(ours), list(theirs))
        n = 0
        for s, cells in ours.items():
            for at, v in cells.items():
                w = theirs.get(s, {}).get(at)
                if v is None:
                    print(f"  {s}!{at} was left to Excel: {show(w)}")
                elif not same([[v]], [[w]]):
                    n += 1
                    print(f"  {s}!{at} HESEB {show(v)} EXCEL {show(w)}")
        print(f"{source}: opened, {sum(map(len, ours.values()))} cells, {n} other")


if __name__ == "__main__":
    main()
