"""Asks Excel which formulas it takes at all, by typing them into a cell.

    takes.py FORMULAS.txt

A workbook with a formula that Excel does not take cannot be opened, so Heseb
must refuse each of these."""
import os
import subprocess
import sys
import time

from common import HESEB, OUT, formulas

SCRIPT = """with timeout of 280 seconds
tell application id "com.microsoft.Excel"
set r to ""
set c to range "Z1" of sheet 1 of workbook "BOOK"
repeat with f in {%s}
try
set value of c to ""
set formula of c to (f as string)
end try
if (formula of c) is "" then
set r to r & "0"
else
set r to r & "1"
end if
end repeat
return r
end tell
end timeout"""


def main():
    asked = formulas(sys.argv[1])
    book = f"takes-{os.getpid()}.xlsx"
    os.makedirs(OUT, exist_ok=True)
    doc = '{"heseb":1,"sheets":[{"name":"Q","rows":[[1]]},{"name":"D","rows":[[1,2,3,4],[1,2,3,4]]}]}'
    subprocess.run([HESEB, "render", "-", "-o", OUT + book], input=doc, text=True, check=True)
    subprocess.run(["open", "-g", "-b", "com.microsoft.Excel", OUT + book])
    time.sleep(6)
    for k in range(0, len(asked), 100):
        some = asked[k:k + 100]
        quoted = ('"=' + f.replace("\\", "\\\\").replace('"', '\\"') + '"' for f in some)
        r = subprocess.run(["osascript", "-"], input=SCRIPT.replace("BOOK", book) % ",".join(quoted), capture_output=True, text=True)
        told = r.stdout.strip()
        if len(told) != len(some):
            sys.exit(r.stderr)
        for f, x in zip(some, told):
            print("ok" if x == "1" else "NO", f, sep="\t", flush=True)
    subprocess.run(["osascript", "-e", f'tell application id "com.microsoft.Excel" to close workbook "{book}" saving no'])


main()
