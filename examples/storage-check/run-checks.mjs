// Check the "IFC in S3 / Azure Blob / a VPS" use cases end to end against local
// stand-ins (storage-mock.mjs): the CLI reading s3://, az:// and http:// models,
// `ifcnext serve` over a bucket, and presigned URLs as a browser would use them.
//
//   node examples/storage-check/run-checks.mjs [path/to/ifcnext]
//
// The binary defaults to target/release/ifcnext(.exe). Ports 9100, 9101, 9200,
// 9300 and 8095-8097 must be free. Nothing leaves this machine; the credentials
// are test values that only the mock knows. Exit code 1 if a check fails.
import { execFile, spawn } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import zlib from "node:zlib";
import { fileURLToPath } from "node:url";
import { start, presign, S3, AZ } from "./storage-mock.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, "../..");
const exe = process.argv[2] ?? path.join(repo, "target/release", process.platform === "win32" ? "ifcnext.exe" : "ifcnext");
if (!fs.existsSync(exe)) {
  console.error(`no ifcnext binary at ${exe}: cargo build --release -p ifcnext-cli, or pass its path`);
  process.exit(2);
}

// ------------------------------------------------------------ the "bucket"
// bim/projects/a: the sample apartment, plain, gzip and gzip without .gz
// bim/projects/b: a test model with openings (and more, if models/ has them)
const store = fs.mkdtempSync(path.join(os.tmpdir(), "ifcnext-storage-"));
const put = (rel, bytes) => {
  const p = path.join(store, "bim", rel);
  fs.mkdirSync(path.dirname(p), { recursive: true });
  fs.writeFileSync(p, bytes);
};
const apartment = fs.readFileSync(path.join(repo, "examples/web-viewer/samples/apartment.ifc"));
put("projects/a/apartment.ifc", apartment);
put("projects/a/apartment.ifc.gz", zlib.gzipSync(apartment));
put("projects/a/apartment-signed-no-ext", zlib.gzipSync(apartment));
put("projects/b/wall_opening.ifc", fs.readFileSync(path.join(repo, "crates/ifcnext-core/tests/data/wall_opening.ifc")));
const requests = path.join(store, "requests.jsonl");
const stop = await start(store, requests);

const AZ_KEY = AZ.key.toString("base64");
const S3_ENV = { AWS_ACCESS_KEY_ID: S3.id, AWS_SECRET_ACCESS_KEY: S3.secret, AWS_ENDPOINT_URL_S3: "http://127.0.0.1:9200" };
const AZ_ENV = { AZURE_STORAGE_BLOB_ENDPOINT: `http://127.0.0.1:9300/${AZ.account}` };
// a clean environment: no real cloud credentials of this machine leak into a check
const base = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^(AWS_|AZURE_STORAGE_)/.test(k)));

const run = (args, env = {}) =>
  new Promise((ok) => execFile(exe, args, { env: { ...base, ...env }, timeout: 120_000 }, (e, stdout, stderr) => ok({ code: e ? (e.code ?? 1) : 0, out: stdout + stderr })));

const results = [];
async function check(id, what, fn) {
  const t0 = performance.now();
  let pass = false, note = "";
  try {
    [pass, note] = await fn();
  } catch (e) {
    note = String(e.message ?? e);
  }
  results.push({ id, what, pass, ms: Math.round(performance.now() - t0), note: note.replace(/\s+/g, " ").trim().slice(0, 110) });
  console.log(`${pass ? "PASS" : "FAIL"}  ${id.padEnd(4)} ${what}${note ? `  (${note.replace(/\s+/g, " ").trim().slice(0, 90)})` : ""}`);
}
const line = (out, key) => out.split("\n").find((l) => l.startsWith(key))?.replace(key, "").trim() ?? "";

// ------------------------------------------------------------ CLI
await check("C1", "CLI reads a model from a web server / VPS (http)", async () => {
  const r = await run(["info", "http://127.0.0.1:9100/bim/projects/a/apartment.ifc"]);
  return [r.code === 0 && line(r.out, "entities") === "517", `entities ${line(r.out, "entities")}`];
});
await check("C2", "CLI unpacks .ifc.gz as it downloads", async () => {
  const r = await run(["info", "http://127.0.0.1:9100/bim/projects/a/apartment.ifc.gz"]);
  return [r.code === 0 && line(r.out, "entities") === "517", `entities ${line(r.out, "entities")}`];
});
await check("C3", "CLI reads s3:// with SigV4 credentials", async () => {
  const r = await run(["elements", "s3://bim/projects/b/wall_opening.ifc", "--type", "IfcWall", "--select", "name,storey", "--format", "csv"], S3_ENV);
  return [r.code === 0 && r.out.includes("Level 1"), r.out.split("\n")[1] ?? r.out];
});
await check("C4", "CLI: S3 without credentials is refused (private bucket)", async () => {
  const r = await run(["info", "s3://bim/projects/a/apartment.ifc"], { AWS_ENDPOINT_URL_S3: S3_ENV.AWS_ENDPOINT_URL_S3 });
  return [r.code !== 0 && r.out.includes("403"), r.out];
});
await check("C5", "CLI: S3 with a wrong secret is refused, secret not printed", async () => {
  const r = await run(["info", "s3://bim/projects/a/apartment.ifc"], { ...S3_ENV, AWS_SECRET_ACCESS_KEY: "wrong-secret-value" });
  return [r.code !== 0 && r.out.includes("403") && !r.out.includes("wrong-secret-value"), r.out];
});
await check("C6", "CLI reads az:// with the account key (Shared Key)", async () => {
  const r = await run(["info", "az://devacct/bim/projects/a/apartment.ifc.gz"], { ...AZ_ENV, AZURE_STORAGE_KEY: AZ_KEY });
  return [r.code === 0 && line(r.out, "entities") === "517", `entities ${line(r.out, "entities")}`];
});
await check("C7", "CLI reads az:// with a SAS token", async () => {
  const r = await run(["info", "az://devacct/bim/projects/a/apartment.ifc"], { ...AZ_ENV, AZURE_STORAGE_SAS_TOKEN: `?${AZ.sas}` });
  return [r.code === 0 && line(r.out, "entities") === "517", `entities ${line(r.out, "entities")}`];
});
await check("C8", "CLI reads a presigned S3 URL, signature not printed on error", async () => {
  const ok = await run(["info", presign("http://127.0.0.1:9200", "bim", "projects/a/apartment-signed-no-ext")]);
  const bad = await run(["info", presign("http://127.0.0.1:9200", "bim", "projects/a/missing.ifc")]);
  return [ok.code === 0 && line(ok.out, "entities") === "517" && bad.code !== 0 && !bad.out.includes("X-Amz-Signature"), bad.out];
});
await check("C9", "CLI converts an s3:// model to GLB (pre-convert for a 3D viewer)", async () => {
  const glb = path.join(store, "wall_opening.glb");
  const r = await run(["convert", "s3://bim/projects/b/wall_opening.ifc", glb], S3_ENV);
  const magic = fs.existsSync(glb) ? fs.readFileSync(glb).subarray(0, 4).toString() : "";
  return [r.code === 0 && magic === "glTF", r.out.split("\n").filter(Boolean).pop() ?? ""];
});

// ------------------------------------------------------------ ifcnext serve
const servers = [];
async function serve(port, root, env, extra = []) {
  const p = spawn(exe, ["serve", "--root", root, "--bind", `127.0.0.1:${port}`, ...extra], { env: { ...base, ...env }, stdio: "pipe" });
  servers.push(p);
  for (let i = 0; i < 100; i++) {
    try {
      if ((await fetch(`http://127.0.0.1:${port}/health`)).ok) return;
    } catch {}
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error(`serve on ${port} did not start`);
}
const api = async (port, q, headers = {}) => {
  const r = await fetch(`http://127.0.0.1:${port}/api/v1/${q}`, { headers });
  return { status: r.status, body: await r.json().catch(() => ({})), headers: r.headers };
};

await check("S0", "serve refuses --allow-upload on a bucket (read-only)", async () => {
  const r = await run(["serve", "--root", "s3://bim/projects", "--allow-upload", "--bind", "127.0.0.1:8099"], S3_ENV);
  return [r.code !== 0 && r.out.includes("read-only"), r.out];
});
try {
  await serve(8095, "s3://bim/projects", S3_ENV, ["--cors", "http://localhost:8000"]);
  await serve(8096, "az://devacct/bim/projects", { ...AZ_ENV, AZURE_STORAGE_KEY: AZ_KEY });
  await serve(8097, "http://127.0.0.1:9100/bim/projects", {});
} catch (e) {
  console.log(`FAIL  serve: ${e.message}`);
}
await check("S1", "serve --root s3://: lists the bucket's models", async () => {
  const r = await api(8095, "models");
  const paths = (r.body.models ?? []).map((m) => m.path);
  return [r.status === 200 && paths.includes("a/apartment.ifc") && paths.includes("b/wall_opening.ifc"), paths.join(", ")];
});
await check("S2", "serve --root s3://: queries a model (group walls by storey)", async () => {
  const r = await api(8095, "group?model=b/wall_opening.ifc&by=storey&types=IfcWall");
  return [r.status === 200 && r.body.rows?.length > 0, JSON.stringify(r.body.rows)];
});
await check("S3", "serve --root s3://: the viewer's origin gets CORS, another is refused", async () => {
  const mine = await api(8095, "info?model=a/apartment.ifc", { Origin: "http://localhost:8000" });
  const other = await api(8095, "info?model=a/apartment.ifc", { Origin: "http://evil.example" });
  return [mine.headers.get("access-control-allow-origin") === "http://localhost:8000" && other.status === 403, `other origin: ${other.status}`];
});
await check("S4", "serve --root s3://: '..' cannot leave the folder", async () => {
  const r = await api(8095, "info?model=../other/x.ifc");
  return [r.status === 403, `${r.status} ${r.body.error?.code}`];
});
await check("S5", "serve --root az://: reads a .ifc.gz", async () => {
  const r = await api(8096, "info?model=a/apartment.ifc.gz");
  return [r.status === 200 && r.body.entities === 517, `entities ${r.body.entities}`];
});
await check("S6", "serve --root https://: opens a model by its path (no listing)", async () => {
  const list = await api(8097, "models");
  const r = await api(8097, "info?model=a/apartment.ifc");
  return [r.status === 200 && r.body.entities === 517 && list.body.models?.length === 0, list.body.note ?? ""];
});

// ------------------------------------------------------------ what a browser does
const origin = { Origin: "http://localhost:8000" };
await check("B1", "presigned S3 URL: GET from the page's origin, with CORS", async () => {
  const r = await fetch(presign("http://127.0.0.1:9200", "bim", "projects/a/apartment.ifc"), { headers: origin });
  return [r.status === 200 && r.headers.get("access-control-allow-origin") === origin.Origin, `${r.status}`];
});
await check("B2", "presigned S3 URL: another key or an expired URL is refused", async () => {
  const u = presign("http://127.0.0.1:9200", "bim", "projects/a/apartment.ifc");
  const other = await fetch(u.replace("apartment.ifc", "apartment.ifc.gz"));
  const old = presign("http://127.0.0.1:9200", "bim", "projects/a/apartment.ifc", 1);
  await new Promise((r) => setTimeout(r, 2100));
  const expired = await fetch(old);
  return [other.status === 403 && expired.status === 403, `other key ${other.status}, expired ${expired.status}`];
});
await check("B3", "presigned GET URL used for HEAD is refused (as on AWS)", async () => {
  const r = await fetch(presign("http://127.0.0.1:9200", "bim", "projects/a/apartment.ifc"), { method: "HEAD" });
  return [r.status === 403, `HEAD ${r.status}: the viewer then downloads to find its cache key`];
});
await check("B4", "a server without CORS headers gives the browser nothing to read", async () => {
  const r = await fetch("http://127.0.0.1:9101/bim/projects/a/apartment.ifc", { headers: origin });
  return [r.status === 200 && !r.headers.get("access-control-allow-origin"), "no Access-Control-Allow-Origin"];
});

// ------------------------------------------------------------ done
for (const p of servers) p.kill();
await stop();
fs.rmSync(store, { recursive: true, force: true });
const failed = results.filter((r) => !r.pass);
console.log(`\n${results.length - failed.length}/${results.length} checks passed`);
process.exit(failed.length ? 1 : 0);
