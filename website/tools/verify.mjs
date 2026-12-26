// Runs the `verify` code blocks of the docs against the real `ifcnext` binary (tools/check.mjs).
// Each "$ command" line runs in a scratch folder (outputs such as wall.glb never land in the
// repository), sample paths (crates/..., sample/...) are made absolute, the beginner guides' sample
// (apartment.ifc) is copied into that folder, and localhost:8080 is a real `ifcnext serve` started
// on a private port.
import { copyFileSync, existsSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { spawn, spawnSync } from "node:child_process";

const PORT = 8471;
/** Files the pages tell the reader to download first, as they are named after the download. */
const DOWNLOADS = { "apartment.ifc": "examples/web-viewer/samples/apartment.ifc" };
const SHELLS = ["C:/Program Files/Git/bin/bash.exe", "/usr/bin/bash", "/bin/sh"];

/** `actual` lines match `expected` lines, "…" matching anything (alone on a line: any lines). */
export function matches(expected, actual) {
  const rx = (line) => new RegExp("^" + line.split("…").map((s) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")).join(".*") + "$");
  const go = (i, j) => {
    if (i === expected.length) return j === actual.length;
    if (expected[i] === "…") {
      for (let k = j; k <= actual.length; k++) if (go(i + 1, k)) return true;
      return false;
    }
    return j < actual.length && rx(expected[i]).test(actual[j]) && go(i + 1, j + 1);
  };
  return go(0, 0);
}

/** "$ cmd" lines and the output lines under each. */
function commands(code) {
  const blocks = [];
  for (const line of code.replace(/\r/g, "").split("\n")) {
    if (line.startsWith("$ ")) blocks.push({ cmd: line.slice(2), out: [] });
    else if (blocks.length) blocks.at(-1).out.push(line.replace(/\s+$/, ""));
  }
  for (const b of blocks) while (b.out.length && b.out.at(-1) === "") b.out.pop();
  return blocks;
}

function startServer(bin, repo, shell) {
  const server = spawn(bin, ["serve", "--root", join(repo, "crates/ifcnext-core/tests/data"), "--bind", `127.0.0.1:${PORT}`], { stdio: "ignore" });
  for (let i = 0; i < 100; i++) {
    if (spawnSync(shell, ["-c", `curl -sf -o /dev/null http://127.0.0.1:${PORT}/health`]).status === 0) break;
    spawnSync(shell, ["-c", "sleep 0.1"]);
  }
  return server;
}

/** Run every example; report differences through `fail(where, message)`. Returns the commands run. */
export function runExamples(examples, repo, fail) {
  const bin = process.env.IFCNEXT_BIN ||
    [join(repo, "target/release/ifcnext.exe"), join(repo, "target/release/ifcnext")].find(existsSync);
  if (!bin) { fail("examples", "no ifcnext binary: run `cargo build --release` or set IFCNEXT_BIN (or pass --no-run)"); return 0; }
  const shell = SHELLS.find(existsSync) || "bash";
  const scratch = mkdtempSync(join(tmpdir(), "ifcnext-docs-"));
  for (const [name, from] of Object.entries(DOWNLOADS)) copyFileSync(join(repo, from), join(scratch, name));
  const server = startServer(bin, repo, shell);
  const slash = (p) => p.replace(/\\/g, "/");
  let ran = 0;
  try {
    for (const { page, code } of examples) for (const b of commands(code)) {
      const cmd = b.cmd
        .replace(/(^|\|\s*|&&\s*|;\s*)ifcnext\b/g, `$1"${slash(bin)}"`)
        .replace(/(^|[\s'"=])(crates|sample)\//g, `$1${slash(repo)}/$2/`)
        .replace(/localhost:8080/g, `127.0.0.1:${PORT}`);
      const r = spawnSync(shell, ["-c", `${cmd} 2>&1`], { cwd: scratch, encoding: "utf8" });
      const actual = (r.stdout || "").replace(/\r/g, "").split("\n").map((l) => l.replace(/\s+$/, ""));
      while (actual.length && actual.at(-1) === "") actual.pop();
      ran++;
      if (!matches(b.out, actual)) {
        fail(page, `example output differs\n  $ ${b.cmd}\n  expected:\n    ${b.out.join("\n    ")}\n  actual:\n    ${actual.join("\n    ")}`);
      }
    }
  } finally {
    server.kill();
    rmSync(scratch, { recursive: true, force: true });
  }
  return ran;
}
