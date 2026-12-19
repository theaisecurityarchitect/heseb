#!/usr/bin/env python3
"""Development only: prepares the tasks for a model and checks what it made.

  python3 -I evals/check.py prepare FOLDER [task ...]   a folder for each task
  python3 -I evals/check.py check FOLDER [task ...]     looks at FOLDER/<task>/result.xlsx
  python3 -I evals/check.py selftest                    whether it tells right from wrong

The programs have to be built before (cargo build --bins --examples); HESEB
and HESEB_SCORE may say where they are. Nothing is sent anywhere, and no
model is started here.
"""
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
BUILT = HERE.parent / "target" / "debug"
PROGRAM = Path(os.environ.get("HESEB") or BUILT / "heseb").resolve()
SCORE = Path(os.environ.get("HESEB_SCORE") or BUILT / "examples" / "score").resolve()
MOST = 64 << 20
SECONDS = 120


def run(*command, given=None):
    """Runs a program to its end; what it says comes back as bytes."""
    return subprocess.run(command, input=given, capture_output=True, timeout=SECONDS)


def made(*command, given=None):
    done = run(*command, given=given)
    if done.returncode:
        sys.exit(done.stderr.decode("utf-8", "replace"))
    return done.stdout


def prepare(task, folder):
    folder.mkdir(parents=True, exist_ok=True)
    ask = task["ask"] + "\n\nUse the program heseb. Leave the workbook as result.xlsx in this folder.\n"
    (folder / "task.txt").write_text(ask, encoding="utf-8")
    for file, text in task.get("give", {}).items():
        (folder / file).write_text(text + "\n", encoding="utf-8")
    for file, example in task.get("make", {}).items():
        document = made(PROGRAM, "example", example)
        (folder / file).write_bytes(made(PROGRAM, "render", "-", "-o", "-", given=document))


def plain(text):
    """One line for a terminal: what a model wrote does not steer it."""
    return "".join(c if c.isprintable() else "?" for c in text)[:300]


def faults(task, path):
    if not path.is_file():
        return ["there is no result.xlsx"]
    if path.stat().st_size > MOST:
        return ["the file is too large"]
    done = run(SCORE, task["id"], path)
    if done.returncode not in (0, 1):
        said = done.stderr.decode("utf-8", "replace").strip().splitlines()
        return [f"the file cannot be read: {plain(said[0]) if said else done.returncode}"]
    found = [plain(line) for line in done.stdout.decode("utf-8", "replace").splitlines()]
    return found or ["the check failed"] if done.returncode else []


def answer(task, file, folder):
    """Makes the workbook of one of the answers."""
    result = folder / "result.xlsx"
    if "sheets" in json.loads(file.read_text(encoding="utf-8")):
        made(PROGRAM, "render", file, "-o", result)
    else:
        prepare(task, folder)
        made(PROGRAM, "edit", folder / "given.xlsx", file, "-o", result)
    return result


def selftest(tasks):
    """Right answers have to pass and wrong ones have to fail."""
    wrong = 0
    for task in tasks:
        files = sorted((HERE / "answers").glob(f"{task['id']}-*.json"))
        good = [f for f in files if f.stem.split("-")[1].startswith("good")]
        if len(good) < 2 or len(files) == len(good):
            wrong += 1
            print(f"WRONG  {task['id']}: it needs two right answers and a wrong one")
        for file in files:
            with tempfile.TemporaryDirectory() as place:
                found = faults(task, answer(task, file, Path(place)))
            if (file in good) == bool(found):
                wrong += 1
                print(f"WRONG  {file.name}: {found or 'was let through'}")
            else:
                print(f"ok     {file.name}{': ' + found[0] if found else ''}")
    sys.exit(wrong != 0)


def main():
    if sys.argv[1:] == ["selftest"]:
        selftest(json.loads((HERE / "tasks.json").read_text(encoding="utf-8"))["tasks"])
    if len(sys.argv) < 3 or sys.argv[1] not in ("prepare", "check"):
        sys.exit(__doc__)
    checks = sys.argv[1] == "check"
    tasks = json.loads((HERE / "tasks.json").read_text(encoding="utf-8"))["tasks"]
    wanted = set(sys.argv[3:]) or {t["id"] for t in tasks}
    unknown = wanted - {t["id"] for t in tasks}
    if unknown:
        sys.exit(f"there is no task {', '.join(sorted(unknown))}")
    needed = SCORE if checks else PROGRAM
    if not needed.is_file():
        sys.exit(f"{needed} is not there; run cargo build --bins --examples first")
    folder, good = Path(sys.argv[2]).resolve(), 0
    for task in (t for t in tasks if t["id"] in wanted):
        place = folder / task["id"]
        if not checks:
            prepare(task, place)
            continue
        try:
            found = faults(task, place / "result.xlsx")
        except Exception as e:  # whatever is in the file, the next one is looked at
            found = [f"the file cannot be read: {plain(str(e))}"]
        good += not found
        print(f"{'ok    ' if not found else 'FAILED'} {task['id']}")
        for fault in found:
            print(f"         {fault}")
    if checks:
        print(f"{good} of {len(wanted)} tasks done")
        sys.exit(good != len(wanted))


main()
