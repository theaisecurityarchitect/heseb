"""Asks Excel what formulas give, beside what Heseb gives.

    ask.py NAME FORMULAS.txt [SHEETS.json]

Heseb writes a workbook with the formulas, Excel for Mac calculates and saves
it, and both results are compared. SHEETS.json is a Heseb document with further
sheets that the formulas may read. With V=1 in the environment those that agree
are shown too."""
import json
import os
import re
import shutil
import subprocess
import sys
import time

from common import BAND, HESEB, OUT, block, english, formulas, grid, lines, same


def excel(script):
    return subprocess.run(
        ["osascript", "-e", "with timeout of 280 seconds\ntell application id "
         f'"com.microsoft.Excel"\n{script}\nend tell\nend timeout'],
        capture_output=True, text=True)


def left_open(report):
    """Which formulas Heseb did not calculate, and why."""
    why = {}

    def walk(o):
        if isinstance(o, dict):
            if "message" in o:
                at = " ".join([o.get("path", ""), o.get("at", ""), o.get("where", ""), o["message"]])
                m = re.search(r"A(\d+)", at)
                if m and "not calculated" in o["message"]:
                    why[(int(m[1]) - 1) // BAND] = o["message"]
            else:
                for v in o.values():
                    walk(v)
        elif isinstance(o, list):
            for v in o:
                walk(v)

    try:
        walk(json.loads(report))
    except ValueError:
        pass
    return why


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
    path, source = OUT + name + ".xlsx", OUT + name + ".json"
    with open(source, "w") as f:
        json.dump(doc, f)
    r = subprocess.run([HESEB, "render", source, "-o", path, "--json"], capture_output=True, text=True)
    if r.returncode:
        sys.exit((r.stdout + r.stderr)[:6000])
    why = left_open(r.stdout or r.stderr)
    shutil.copy(path, OUT + name + ".heseb.xlsx")
    ours = grid(path)
    subprocess.run(["open", "-g", "-b", "com.microsoft.Excel", path])
    for _ in range(90):
        time.sleep(1)
        if name + ".xlsx" in excel("return name of every workbook").stdout:
            break
    else:
        sys.exit("NOT OPEN: Excel may show a message, because it cannot read the file")
    before = os.path.getmtime(path)
    saved = excel(f'set w to workbook "{name}.xlsx"\ncalculate full rebuild\nsave w')
    closed = excel(f'close workbook "{name}.xlsx" saving no')
    if os.path.getmtime(path) == before:
        print("NOT SAVED", saved.stderr, closed.stderr)
    theirs = {k: english(v) for k, v in grid(path).items()}
    n = [0, 0, 0]
    for i, f in enumerate(asked):
        x, y = block(ours, i), block(theirs, i)
        if i in why or (not x and y):
            n[1] += 1
            print("?", f, "\n    EXCEL", lines(y), "\n    why:", why.get(i, "(blank)")[-160:])
        elif same(x, y):
            n[0] += 1
            if os.environ.get("V"):
                print("=", f, "  ", lines(y))
        else:
            n[2] += 1
            print("X", f, "\n    EXCEL", lines(y), "\n    HESEB", lines(x))
    print(n[0], "same", n[1], "unknown", n[2], "DIFFERENT")


if __name__ == "__main__":
    main()
