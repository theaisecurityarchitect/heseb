"""Like ask.py, for a workbook that counts its days from 1904.

    ask1904.py NAME FORMULAS.txt [SHEETS.json]

With KEEP=FILE in the environment the answers on which both agree are written
there, for tests/excel. Heseb calculates such formulas only in workbooks that exist already. So one is
written, told to count from 1904 and freed of its results; then Heseb changes a
cell of it, which calculates the rest."""
import json
import os
import re
import subprocess
import sys
import time
import zipfile

from ask import excel
from common import BAND, HESEB, OUT, block, english, formulas, grid, lines, same, word


def run(*args):
    r = subprocess.run([HESEB, *args, "--json"], capture_output=True, text=True)
    if r.returncode:
        sys.exit((r.stdout + r.stderr)[:6000])


def main():
    name, asked = sys.argv[1], formulas(sys.argv[2])
    os.makedirs(OUT, exist_ok=True)
    doc = {"sheets": []}
    if len(sys.argv) > 3:
        with open(sys.argv[3]) as f:
            doc = json.load(f)
    doc["heseb"] = 1
    cells = {f"A{i * BAND + 1}": {"formula": f} for i, f in enumerate(asked)}
    doc["sheets"] = [{"name": "Q", "cells": cells}] + doc["sheets"]
    path, usual = OUT + name + ".xlsx", OUT + name + ".1900.xlsx"
    with open(OUT + name + ".json", "w") as f:
        json.dump(doc, f)
    run("render", OUT + name + ".json", "-o", usual)
    old = zipfile.ZipFile(usual)
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as new:
        for part in old.namelist():
            data = old.read(part).decode() if part.endswith((".xml", ".rels")) else old.read(part)
            if part == "xl/workbook.xml":
                data, n = re.subn(r"<workbookPr\b", '<workbookPr date1904="1"', data)
                assert n == 1
            if part == "xl/worksheets/sheet1.xml":
                data = re.sub(r"<v[^>]*>[^<]*</v>|<v/>", "", data)
                data = re.sub(r'(<c [^>]*) t="(?:str|e|b|s)"', r"\1", data)
            new.writestr(part, data)
    with open(OUT + name + ".change.json", "w") as f:
        json.dump({"heseb": 1, "cells": {"Q": {"ZZ1": 1}}}, f)
    run("edit", path, OUT + name + ".change.json", "-o", OUT + name + ".heseb.xlsx")
    ours = {k: v for k, v in grid(OUT + name + ".heseb.xlsx").items() if k[1] < 700}
    subprocess.run(["open", "-g", "-b", "com.microsoft.Excel", path])
    for _ in range(90):
        time.sleep(1)
        if name + ".xlsx" in excel("return name of every workbook").stdout:
            break
    else:
        sys.exit("NOT OPEN: Excel may show a message, because it cannot read the file")
    excel(f'set w to workbook "{name}.xlsx"\ncalculate full rebuild\nsave w')
    excel(f'close workbook "{name}.xlsx" saving no')
    theirs = {k: english(v) for k, v in grid(path).items()}
    n, kept = [0, 0, 0], []
    for i, f in enumerate(asked):
        # Of results over several cells the first one is compared.
        x, y = ([r[:1] for r in block(g, i)[:1]] for g in (ours, theirs))
        if not x:
            n[1] += 1
            print("?", f, "\n    EXCEL", lines(y))
        elif same(x, y):
            n[0] += 1
            if "TEXT(" not in f:
                kept.append(f"{f}\t{word(y[0][0])}\n")
            if os.environ.get("V"):
                print("=", f, "  ", lines(y))
        else:
            n[2] += 1
            print("X", f, "\n    EXCEL", lines(y), "\n    HESEB", lines(x))
    print(n[0], "same", n[1], "unknown", n[2], "DIFFERENT")
    if os.environ.get("KEEP"):
        with open(os.environ["KEEP"], "w") as out:
            out.writelines(kept)


if __name__ == "__main__":
    main()
