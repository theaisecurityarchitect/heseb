"""Keeps answers of Excel that Heseb gives too, as lines for tests/excel.

    keep.py OUT.tsv COUNT FORMULAS.txt...

The formulas must have been asked with ask.py under the names of their files.
Of more than COUNT some are picked."""
import json
import os
import random
import sys

from common import OUT, block, english, formulas, grid, same


def word(v):
    if v is None:
        return ""
    if isinstance(v, tuple):
        return v[1]
    if isinstance(v, (str, bool)):
        return json.dumps(v, ensure_ascii=False)
    return repr(int(v)) if v == int(v) and abs(v) < 1e15 else "%.12g" % v


def main():
    random.seed(1)
    out = []
    for path in sys.argv[3:]:
        name = os.path.basename(path)[:-4]
        theirs = {k: english(v) for k, v in grid(f"{OUT}{name}.xlsx").items()}
        ours = grid(f"{OUT}{name}.heseb.xlsx")
        for i, f in enumerate(formulas(path)):
            e, h = block(theirs, i), block(ours, i)
            # Texts that Excel wrote in the way of its own country are left out.
            texts = [[v if isinstance(v, str) else None for v in r] for r in e]
            plain = texts == [[v if isinstance(v, str) else None for v in r] for r in h]
            if e and plain and same(e, h) and "Q!" not in f and "ROW()" not in f and "_x00" not in str(e):
                out.append((f, e))
    count = int(sys.argv[2])
    out = random.sample(out, count) if len(out) > count else out
    with open(sys.argv[1], "w") as f:
        for formula, e in out:
            f.write(formula + "\t" + "\t;\t".join("\t".join(map(word, r)) for r in e) + "\n")
    print(len(out), "kept,", os.path.getsize(sys.argv[1]), "bytes")


main()
