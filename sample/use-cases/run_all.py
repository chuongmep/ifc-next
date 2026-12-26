"""Runs every case and compares its answers with the expected ones.

    python run_all.py            all cases
    python run_all.py wall 07    only cases with "wall" or "07" in the file name
    python run_all.py --readme   writes the table of cases in README.md again

Exit code 1 when a case fails, or when a limit is gone and its case has to be updated.
"""
import ast
import os
import re
import subprocess
import sys
import time

sys.stdout.reconfigure(encoding="utf-8")
HERE = os.path.dirname(os.path.abspath(__file__))
CASES = os.path.join(HERE, "cases")
TOPICS = [
    (1, "Open and read a file"), (13, "Building structure"), (25, "Properties and quantities"), (43, "Tables for other programs"),
    (51, "Check the quality of a model"), (65, "3D shapes"), (81, "Clashes and versions"), (89, "Change and create files"),
    (101, "Quantity takeoff"), (108, "Units"), (114, "Materials"),
]


def cases():
    return sorted(f for f in os.listdir(CASES) if re.match(r"\d{3}_.*\.py$", f))


def about(file):
    """Title, need, source and limit from the first lines of a case."""
    with open(os.path.join(CASES, file), encoding="utf-8") as f:
        lines = ast.get_docstring(ast.parse(f.read())).splitlines()
    fields = dict(line.split(": ", 1) for line in lines[1:] if ": " in line)
    return {"title": lines[0], "need": fields["Need"], "source": fields["From"], "limit": fields.get("Limit")}


def write_readme():
    table, limits = [], []
    for file in cases():
        n, a = int(file[:3]), about(file)
        for first, topic in TOPICS:
            if n == first:
                table += ["", f"### {topic}", "", "| Case | What it does | Asked in |", "|---|---|---|"]
        table.append(f"| [{file[:3]}](cases/{file}) | {a['title']} | {a['source']} |")
        if a["limit"]:
            limits.append(f"| [{file[:3]}](cases/{file}) | {a['limit']} |")
    path = os.path.join(HERE, "README.md")
    with open(path, encoding="utf-8") as f:
        text = f.read()
    for name, lines in [("cases", table[1:]), ("limits", ["| Case | Limit |", "|---|---|", *limits])]:
        start, end = f"<!-- {name} -->\n", f"<!-- end of {name} -->"
        text = text[:text.index(start) + len(start)] + "\n" + "\n".join(lines) + "\n\n" + text[text.index(end):]
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        f.write(text)
    print(f"README.md: {len(cases())} cases, {len(limits)} limits")


def main():
    words = sys.argv[1:]
    if words == ["--readme"]:
        return write_readme()
    count = {"OK": 0, "LIMIT": 0, "FAILED": 0}
    chosen = [f for f in cases() if not words or any(w in f for w in words)]
    for file in chosen:
        start = time.time()
        run = subprocess.run([sys.executable, os.path.join(CASES, file)], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, encoding="utf-8", errors="replace")
        notes = [line for line in run.stdout.splitlines() if line.startswith("LIMIT: ")]
        result = "FAILED" if run.returncode else "LIMIT" if notes else "OK"
        count[result] += 1
        print(f"{result:6} {file[:-3]:36} {time.time() - start:5.2f} s", flush=True)
        for line in run.stdout.splitlines() if run.returncode else notes:
            print("       ", line)
    print(f"\n{len(chosen)} cases: {count['OK']} OK, {count['LIMIT']} show a limit, {count['FAILED']} failed")
    return 1 if count["FAILED"] or not chosen else 0


if __name__ == "__main__":
    sys.exit(main())
