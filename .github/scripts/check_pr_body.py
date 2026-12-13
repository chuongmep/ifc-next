"""Check that a pull request description follows .github/pull_request_template.md.

    python .github/scripts/check_pr_body.py < body.md        # exit 1 and a list of problems if not

Every section of the template must be there and filled in: Summary (text, not only the
comment), Type of Change (at least one box ticked), How to Test (real steps, not the empty
"1. / 2."), and the whole Checklist (each item present, ticked or not). Screenshots /
Recordings is optional: the template says to delete it when there are none.
"""
import re
import sys
from pathlib import Path

TEMPLATE = Path(__file__).resolve().parents[1] / "pull_request_template.md"
REQUIRED = ["Summary", "Type of Change", "How to Test", "Checklist"]


def sections(text):
    """'## Heading' -> its body (comments removed)."""
    text = re.sub(r"<!--[\s\S]*?-->", "", text.replace("\r\n", "\n"))
    out, name = {}, None
    for line in text.split("\n"):
        m = re.match(r"^##\s+(.+?)\s*$", line)
        if m:
            name = m.group(1)
            out[name] = []
        elif name:
            out[name].append(line)
    return {k: "\n".join(v).strip() for k, v in out.items()}


def boxes(body):
    """'- [x] text' lines -> (ticked, text without its parenthesised or colon notes)."""
    out = []
    for m in re.finditer(r"^\s*[-*]\s+\[([ xX])\]\s+(.+)$", body, re.M):
        out.append((m.group(1) != " ", m.group(2).strip()))
    return out


def key(item):
    """The start of a checklist item, enough to match it whatever notes were added."""
    return re.sub(r"[^a-z0-9]+", " ", item.lower()).strip()[:28]


def check(body, template=None):
    template = template if template is not None else TEMPLATE.read_text(encoding="utf-8")
    got, want = sections(body), sections(template)
    problems = []
    for name in REQUIRED:
        if name not in got:
            problems.append(f'missing section "## {name}"')
    if "Summary" in got and len(re.sub(r"\s+", " ", got["Summary"])) < 20:
        problems.append("Summary is empty: say what changed and why")
    if "Type of Change" in got:
        b = boxes(got["Type of Change"])
        if not any(t for t, _ in b):
            problems.append("Type of Change: tick at least one box")
    if "How to Test" in got:
        steps = [l for l in got["How to Test"].split("\n") if l.strip()]
        real = [l for l in steps if not re.fullmatch(r"\s*\d+\.\s*", l)]
        if not real:
            problems.append("How to Test is empty: give the commands or steps a reviewer can run")
    if "Checklist" in got:
        have = {key(t) for _, t in boxes(got["Checklist"])}
        for _, item in boxes(want.get("Checklist", "")):
            if key(item) not in have:
                problems.append(f'Checklist item missing: "{item}"')
    return problems


if __name__ == "__main__":
    body = sys.stdin.read()
    problems = check(body)
    if problems:
        print("The pull request description does not follow .github/pull_request_template.md:")
        for p in problems:
            print(f"- {p}")
        print("Edit the description (any section may say why it does not apply); this check runs again.")
        sys.exit(1)
    print("The pull request description follows the template.")
