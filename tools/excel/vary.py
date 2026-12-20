"""Makes many formulas out of a few: each call with each of its arguments
replaced by other kinds of input.

    vary.py CALLS.txt OUT-PREFIX [COUNT]

Formulas that Heseb refuses are left out, as a workbook with them could not be
written. The rest goes into OUT-PREFIX0.txt and so on, COUNT (1500) to a file.
CALLS.txt holds one working call of a function to a line, as calls.txt does."""
import json
import re
import subprocess
import sys

from common import HESEB, ROOT, formulas

KINDS = [
    "", "D!F3", "D!D4", "D!A2", "D!D2:D4", "D!C2:E2", "(D!D2:D3,D!E2:E3)", "{1;2}", "{1,2}", "{1,2;3,4}",
    "D!D2:D4*1", '"x"', '"2"', '""', "TRUE", "1/0", "-1", "0", "1.7", "3", "1E+10",
]


def parts(call):
    """The name and the arguments of a call."""
    name, rest = call.split("(", 1)
    out, depth, quoted, now = [], 0, False, ""
    for c in rest[:-1]:
        if c == '"':
            quoted = not quoted
        if not quoted and c in "({[":
            depth += 1
        if not quoted and c in ")}]":
            depth -= 1
        if c == "," and not quoted and depth == 0:
            out.append(now)
            now = ""
        else:
            now += c
    return name, (out + [now] if rest != ")" else [])


def refused(some):
    """Which of the formulas Heseb refuses."""
    bad = set()
    with open(ROOT + "/crates/heseb/tests/excel/data.json") as f:
        data = json.load(f)["sheets"]
    while True:
        left = {f"A{i + 1}": {"formula": f} for i, f in enumerate(some) if i not in bad}
        doc = {"heseb": 1, "sheets": [{"name": "Q", "cells": left}] + data}
        r = subprocess.run([HESEB, "check", "-", "--json"], input=json.dumps(doc), capture_output=True, text=True)
        told = json.loads(r.stdout or r.stderr)
        new = {int(m[1]) - 1 for p in told.get("problems", []) if (m := re.search(r"/cells/A(\d+)", p["path"]))} - bad
        if not new:
            return bad
        bad |= new


def main():
    out = []
    for call in formulas(sys.argv[1]):
        name, args = parts(call)
        out.append(call)
        for i in range(len(args)):
            out.append(f"{name}({','.join(args[:i])})")
            for kind in KINDS:
                if len(args) > 1 or kind:
                    out.append(f"{name}({','.join(args[:i] + [kind] + args[i + 1:])})")
    out = list(dict.fromkeys(out))
    count = int(sys.argv[3]) if len(sys.argv) > 3 else 1500
    files = 0
    good = []
    for k in range(0, len(out), 1000):
        some = out[k:k + 1000]
        bad = refused(some)
        good += [f for i, f in enumerate(some) if i not in bad]
    for k in range(0, len(good), count):
        with open(f"{sys.argv[2]}{files}.txt", "w") as f:
            f.write("\n".join(good[k:k + count]) + "\n")
        files += 1
    print(len(out), "made,", len(out) - len(good), "refused,", files, "files")


main()
