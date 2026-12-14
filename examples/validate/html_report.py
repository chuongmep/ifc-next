"""Validation reports as one HTML page (no dependencies, works offline).

Used by validate.py, and on its own on the JSON that the CLI writes:

    ifcnext -f json validate model.ifc --rules handover.ids --rules revit-health.json > report.json
    python html_report.py report.json            # -> report.html
"""
from __future__ import annotations

import html
import json
import sys
from pathlib import Path
from typing import Any, Dict, List

STATUS = {
    "passed": ("PASSED", "#2e7d32"),
    "failed": ("FAILED", "#c62828"),
    "not_applicable": ("N/A", "#757575"),
    "empty": ("NO ELEMENTS", "#757575"),
}
SEVERITY = {"error": "#c62828", "warning": "#b26a00", "info": "#1565c0"}
RESULT = {"fail": "failed", "missing": "missing value", "error": "error"}
ROWS = 200  # failures listed per rule in the page (the JSON and CSV have them all)

CSS = """
body{font:14px/1.45 system-ui,Segoe UI,sans-serif;margin:24px auto;max-width:1200px;padding:0 16px;color:#222}
h1{margin:0 0 4px} h2{margin:28px 0 8px;font-size:18px} h2 small{font-weight:400;color:#666;font-size:13px}
.kpi{display:flex;gap:12px;flex-wrap:wrap;margin:16px 0} .kpi div{border:1px solid #ddd;border-radius:8px;padding:10px 14px;min-width:110px}
.kpi b{display:block;font-size:22px} .kpi span{color:#666;font-size:12px}
details{border:1px solid #e3e3e3;border-radius:8px;margin:6px 0;background:#fff}
summary{cursor:pointer;padding:8px 12px;display:flex;gap:10px;align-items:center;flex-wrap:wrap}
.st{color:#fff;border-radius:4px;padding:1px 7px;font-size:11px;font-weight:600;min-width:78px;text-align:center}
.sev{font-size:12px;width:56px} .frac{color:#666;margin-left:auto;font-size:12px}
.bar{width:120px;height:6px;background:#f1d4d4;border-radius:3px;overflow:hidden} .bar i{display:block;height:100%;background:#2e7d32}
.body{padding:4px 14px 12px} code{font-size:12px;color:#444;word-break:break-word}
table{border-collapse:collapse;width:100%;margin-top:8px;font-size:12px}
th,td{border-bottom:1px solid #eee;padding:4px 6px;text-align:left;vertical-align:top}
th{background:#fafafa} td.v{color:#555} .note{color:#666;font-size:12px;margin:6px 0 0}
"""


def reports_of(data: Dict[str, Any]) -> List[Dict[str, Any]]:
    """One report per rule set: the CLI writes {"reports": [...]} for several --rules."""
    return data["reports"] if "reports" in data else [data]


def rule_html(x: Dict[str, Any]) -> str:
    e = html.escape
    label, colour = STATUS.get(x["status"], (x["status"], "#555"))
    model_rule = x.get("scope_kind") == "model"
    if model_rule:
        frac, bar = "whole model", ""
    else:
        frac = f'{x.get("passed", 0)}/{x.get("applicable", 0)} passed'
        if x.get("missing"):
            frac += f', {x["missing"]} missing'
        bar = ""
        if x.get("applicable"):
            bar = f'<div class="bar"><i style="width:{100 * x.get("passed", 0) / x["applicable"]:.1f}%"></i></div>'
    body = (f'<code>if: {e(x["if"])}</code><br>' if x.get("if") else "") + f'<code>{e(x.get("check", ""))}</code>'
    for f in x.get("fields_without_value") or []:
        body += f'<p class="note">note: no element in scope has a value for [{e(f)}]: a misspelt field, or one the export left out</p>'
    for h in x.get("hints") or []:
        body += f'<p class="note">note: {e(h)}</p>'
    fails = x.get("failures") or []
    if model_rule:
        body += "".join(f'<p class="note"><b>{e(f.get("message") or "")}</b></p>' for f in fails)
    elif fails:
        rows = []
        for f in fails[:ROWS]:
            values = "; ".join(f"{e(k)} = {e(str(v))}" for k, v in (f.get("values") or {}).items())
            rows.append(
                f'<tr><td>#{f.get("id", "")}</td><td>{e(f.get("type", ""))}</td><td>{e(f.get("name") or "")}</td>'
                f'<td>{e(RESULT.get(f.get("result"), f.get("result", "")))}</td><td>{e(f.get("message") or "")}</td>'
                f'<td class="v">{values}</td></tr>')
        body += ("<table><tr><th>id</th><th>class</th><th>name</th><th>result</th><th>message</th><th>values read</th></tr>"
                 + "".join(rows) + "</table>")
        rest = x.get("failed", 0) + x.get("missing", 0) + x.get("errors", 0) - min(len(fails), ROWS)
        if rest > 0:
            body += f'<p class="note">... and {rest} more (see the JSON or CSV report)</p>'
    opened = " open" if x["status"] == "failed" and x.get("severity") == "error" else ""
    return (f'<details{opened}><summary><span class="st" style="background:{colour}">{label}</span>'
            f'<span class="sev" style="color:{SEVERITY.get(x.get("severity"), "#555")}">{e(x.get("severity", ""))}</span>'
            f'<b>{e(x["id"])}</b> {e(x.get("name") or "")} <span class="frac">{frac}</span>{bar}</summary>'
            f'<div class="body">{body}</div></details>')


def render(data: Dict[str, Any], title: str) -> str:
    """The page for a report (or {"reports": [...]})."""
    e = html.escape
    reports = reports_of(data)
    rules = sum(r["summary"]["rules"] for r in reports)
    passed = sum(r["summary"]["rules_passed"] for r in reports)
    failed = sum(r["summary"]["rules_failed"] for r in reports)
    issues = sum(r["summary"]["issues"] for r in reports)
    ms = sum(r["ms"] for r in reports)
    parts = []
    for r in reports:
        s = r["summary"]
        source = f' · {e(r["source"])}' if r.get("source") else ""
        parts.append(f'<h2>{e(r.get("name") or "Rules")} <small>{s["rules_passed"]}/{s["rules"]} rules passed · '
                     f'{s["issues"]} issues · {r["ms"]:.0f} ms{source}</small></h2>')
        parts.extend(rule_html(x) for x in r["rules"])
    return f"""<!DOCTYPE html><html lang="en"><head><meta charset="utf-8"><title>{e(title)}</title>
<meta name="viewport" content="width=device-width, initial-scale=1"><style>{CSS}</style></head><body>
<h1>{e(title)}</h1>
<div style="color:#666">{e(reports[0].get("schema", ""))} · {max(r["elements"] for r in reports)} elements checked · ifcnext validate</div>
<div class="kpi"><div><b>{rules}</b><span>rules</span></div><div><b style="color:#2e7d32">{passed}</b><span>passed</span></div>
<div><b style="color:#c62828">{failed}</b><span>failed</span></div><div><b>{issues}</b><span>issues (elements)</span></div>
<div><b>{ms:.0f} ms</b><span>checking time</span></div></div>
{"".join(parts)}
</body></html>"""


if __name__ == "__main__":
    if len(sys.argv) < 2:
        sys.exit("usage: python html_report.py report.json [report.html]")
    src = Path(sys.argv[1])
    out = Path(sys.argv[2]) if len(sys.argv) > 2 else src.with_suffix(".html")
    out.write_text(render(json.loads(src.read_text(encoding="utf-8-sig")), f"Validation report: {src.stem}"), encoding="utf-8")
    print(out)
