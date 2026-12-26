"""Size of the workspace: lines of Rust and test functions of the crates. python repository.py"""
import re
import subprocess

from common import ROOT, save, say

files = [ROOT / f for f in subprocess.run(["git", "-C", str(ROOT), "ls-files", "crates/*.rs"], capture_output=True, text=True).stdout.split()]
text = [f.read_text(encoding="utf-8") for f in files]
save("repository.json", {"rust_files": len(files), "rust_lines": sum(x.count("\n") for x in text), "test_functions": sum(len(re.findall(r"^\s*#\[(?:tokio::)?test\b", x, re.M)) for x in text)})
say((ROOT / "paper/data/repository.json").read_text())
