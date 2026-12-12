// Local stand-ins for the three places a team keeps IFC files, to test ifcnext
// against them without a cloud account:
//   :9100  VPS / nginx-like static server (GET, HEAD, Range, ETag, CORS)
//   :9101  the same files with NO CORS headers (what a misconfigured bucket does)
//   :9200  S3, path-style, verifying AWS Signature V4 (headers and presigned URLs)
//   :9300  Azure Blob (Azurite-style /account/container/blob), verifying Shared Key or a SAS token
// Usage: node examples/storage-check/storage-mock.mjs <storeRoot> <logFile>  (see README.md)
// <storeRoot>/<bucket>/<key> holds the objects; the S3 bucket and the Azure container are both "bim".
import http from "node:http";
import fs from "node:fs";
import path from "node:path";
import crypto from "node:crypto";
import { fileURLToPath } from "node:url";

let root, logFile; // set by start()
export const S3 = { id: "TESTKEYID", secret: "test-secret-not-real", region: "us-east-1" };
export const AZ = { account: "devacct", key: Buffer.from("test-account-key-not-real-0123456789"), sas: "sv=2022-11-02&sp=rl&sig=TESTSIG" };
const VPS_TOKEN = "sig=demo-presign";

const log = (o) => logFile && fs.appendFileSync(logFile, JSON.stringify({ t: new Date().toISOString(), ...o }) + "\n");
const sha256 = (d) => crypto.createHash("sha256").update(d).digest("hex");
const hmac = (k, d) => crypto.createHmac("sha256", k).update(d).digest();
// RFC 3986 encoding as SigV4 wants it
const enc = (s) => encodeURIComponent(s).replace(/[!'()*]/g, (c) => "%" + c.charCodeAt(0).toString(16).toUpperCase());

function fileOf(rel) {
  const p = path.resolve(root, ...rel.split("/").filter(Boolean));
  if (!p.startsWith(path.resolve(root) + path.sep)) return null;
  try {
    const st = fs.statSync(p);
    return st.isFile() ? { p, st } : null;
  } catch {
    return null;
  }
}

// the viewer pages allowed by CORS: any http://localhost:PORT or http://127.0.0.1:PORT
const allowed = (o) => /^http:\/\/(localhost|127\.0\.0\.1):\d+$/.test(o ?? "");
function cors(res, on) {
  if (!on) return;
  const o = res.req.headers.origin;
  if (!allowed(o)) return;
  res.setHeader("Access-Control-Allow-Origin", o);
  res.setHeader("Vary", "Origin");
  res.setHeader("Access-Control-Allow-Methods", "GET, HEAD");
  res.setHeader("Access-Control-Allow-Headers", "Range, If-None-Match");
  res.setHeader("Access-Control-Expose-Headers", "ETag, Content-Length, Content-Range, Last-Modified");
}

/** Send an object: HEAD, GET, or GET with a single "bytes=a-b" / "bytes=a-" range. */
function sendFile(req, res, f) {
  const etag = `"${f.st.size.toString(16)}-${Math.floor(f.st.mtimeMs).toString(16)}"`;
  res.setHeader("ETag", etag);
  res.setHeader("Last-Modified", f.st.mtime.toUTCString());
  res.setHeader("Accept-Ranges", "bytes");
  res.setHeader("Content-Type", "application/octet-stream");
  const m = /^bytes=(\d+)-(\d*)$/.exec(req.headers.range ?? "");
  let start = 0, end = f.st.size - 1, status = 200;
  if (m) {
    start = +m[1];
    end = m[2] ? Math.min(+m[2], end) : end;
    status = 206;
    res.setHeader("Content-Range", `bytes ${start}-${end}/${f.st.size}`);
  }
  res.setHeader("Content-Length", end - start + 1);
  res.writeHead(status);
  if (req.method === "HEAD") return res.end();
  fs.createReadStream(f.p, { start, end }).pipe(res);
}

function deny(res, code, msg) {
  res.writeHead(code, { "Content-Type": "application/xml" });
  res.end(`<?xml version="1.0"?><Error><Code>${msg}</Code></Error>`);
}

function walk(dir, base = "") {
  const out = [];
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    const rel = base ? `${base}/${e.name}` : e.name;
    if (e.isDirectory()) out.push(...walk(path.join(dir, e.name), rel));
    else out.push({ key: rel, size: fs.statSync(path.join(dir, e.name)).size });
  }
  return out;
}

// ---------------------------------------------------------------- VPS
function vps(withCors) {
  return (req, res) => {
    const u = new URL(req.url, "http://x");
    cors(res, withCors);
    if (req.method === "OPTIONS") return res.writeHead(204).end();
    // /private/... works only with the "presigned" query, like a signed S3 URL
    let rel = decodeURIComponent(u.pathname);
    if (rel.startsWith("/private/")) {
      if (u.search.slice(1) !== VPS_TOKEN) return log({ srv: "vps", m: req.method, url: req.url, status: 403 }), deny(res, 403, "AccessDenied");
      rel = rel.slice("/private".length);
    }
    const f = fileOf(rel);
    log({ srv: withCors ? "vps" : "vps-nocors", m: req.method, url: req.url, range: req.headers.range, origin: req.headers.origin, status: f ? (req.headers.range ? 206 : 200) : 404 });
    if (!f) return deny(res, 404, "NoSuchKey");
    sendFile(req, res, f);
  };
}

// ---------------------------------------------------------------- S3
function sigKey(date, region) {
  return hmac(hmac(hmac(hmac("AWS4" + S3.secret, date), region), "s3"), "aws4_request");
}
function canonicalQuery(u, skip) {
  return [...u.searchParams].filter(([k]) => k !== skip).map(([k, v]) => [enc(k), enc(v)]).sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : a[1] < b[1] ? -1 : 1)).map(([k, v]) => `${k}=${v}`).join("&");
}
/** Verify an S3 request; returns null when it is valid, else the reason. */
function s3Verify(req, u) {
  const q = u.searchParams;
  const canonPath = u.pathname.split("/").map((s) => enc(decodeURIComponent(s))).join("/");
  if (q.has("X-Amz-Signature")) {
    // presigned URL
    const cred = q.get("X-Amz-Credential").split("/");
    if (cred[0] !== S3.id) return "unknown key id";
    const amzDate = q.get("X-Amz-Date");
    const expires = +q.get("X-Amz-Expires");
    const t = Date.UTC(+amzDate.slice(0, 4), +amzDate.slice(4, 6) - 1, +amzDate.slice(6, 8), +amzDate.slice(9, 11), +amzDate.slice(11, 13), +amzDate.slice(13, 15));
    if (Date.now() > t + expires * 1000) return "expired";
    const signed = q.get("X-Amz-SignedHeaders").split(";");
    const ch = signed.map((h) => `${h}:${String(req.headers[h]).trim()}\n`).join("");
    const creq = [req.method, canonPath, canonicalQuery(u, "X-Amz-Signature"), ch, signed.join(";"), "UNSIGNED-PAYLOAD"].join("\n");
    const sts = ["AWS4-HMAC-SHA256", amzDate, cred.slice(1).join("/"), sha256(creq)].join("\n");
    return hmac(sigKey(cred[1], cred[2]), sts).toString("hex") === q.get("X-Amz-Signature") ? null : "bad presigned signature";
  }
  const auth = req.headers.authorization ?? "";
  const m = /^AWS4-HMAC-SHA256 Credential=([^/]+)\/(\d{8})\/([^/]+)\/s3\/aws4_request, ?SignedHeaders=([^,]+), ?Signature=([0-9a-f]{64})$/.exec(auth);
  if (!m) return auth ? "malformed Authorization" : "anonymous";
  const [, id, date, region, signedH, sig] = m;
  if (id !== S3.id) return "unknown key id";
  const signed = signedH.split(";");
  const ch = signed.map((h) => `${h}:${String(req.headers[h]).trim().replace(/\s+/g, " ")}\n`).join("");
  const creq = [req.method, canonPath, canonicalQuery(u), ch, signedH, req.headers["x-amz-content-sha256"]].join("\n");
  const sts = ["AWS4-HMAC-SHA256", req.headers["x-amz-date"], `${date}/${region}/s3/aws4_request`, sha256(creq)].join("\n");
  return hmac(sigKey(date, region), sts).toString("hex") === sig ? null : "bad signature";
}
function s3(req, res) {
  const u = new URL(req.url, "http://x");
  cors(res, true);
  if (req.method === "OPTIONS") return res.writeHead(204).end();
  const why = s3Verify(req, u);
  const [, bucket, ...rest] = u.pathname.split("/");
  const key = rest.map(decodeURIComponent).join("/");
  log({ srv: "s3", m: req.method, path: u.pathname, list: u.searchParams.get("list-type"), presigned: u.searchParams.has("X-Amz-Signature"), auth: why ?? "ok" });
  if (why) return deny(res, 403, why === "anonymous" ? "AccessDenied" : "SignatureDoesNotMatch");
  if (bucket !== "bim") return deny(res, 404, "NoSuchBucket");
  if (!key && u.searchParams.get("list-type") === "2") {
    const prefix = u.searchParams.get("prefix") ?? "";
    const items = walk(path.join(root, bucket)).filter((o) => o.key.startsWith(prefix));
    res.writeHead(200, { "Content-Type": "application/xml" });
    return res.end(`<?xml version="1.0" encoding="UTF-8"?><ListBucketResult><Name>${bucket}</Name><Prefix>${prefix}</Prefix><KeyCount>${items.length}</KeyCount><IsTruncated>false</IsTruncated>${items.map((o) => `<Contents><Key>${o.key}</Key><Size>${o.size}</Size></Contents>`).join("")}</ListBucketResult>`);
  }
  const f = fileOf(`${bucket}/${key}`);
  if (!f) return deny(res, 404, "NoSuchKey");
  sendFile(req, res, f);
}

// ---------------------------------------------------------------- Azure
function azVerify(req, u) {
  const q = u.searchParams;
  if (q.has("sig")) return q.get("sig") === "TESTSIG" && q.get("sp")?.includes("r") ? null : "bad SAS";
  const auth = req.headers.authorization ?? "";
  const m = /^SharedKey ([^:]+):(.+)$/.exec(auth);
  if (!m) return "anonymous";
  if (m[1] !== AZ.account) return "unknown account";
  const h = (n) => req.headers[n] ?? "";
  const ms = Object.keys(req.headers).filter((k) => k.startsWith("x-ms-")).sort().map((k) => `${k}:${String(req.headers[k]).trim()}\n`).join("");
  // emulator addressing: the account is in the path, and the resource names it again
  let resource = `/${AZ.account}${u.pathname}`;
  for (const k of [...new Set([...q.keys()])].map((k) => k.toLowerCase()).sort()) resource += `\n${k}:${q.getAll(k).sort().join(",")}`;
  const len = h("content-length") === "0" ? "" : h("content-length");
  const sts = [req.method, h("content-encoding"), h("content-language"), len, h("content-md5"), h("content-type"), h("date"), h("if-modified-since"), h("if-match"), h("if-none-match"), h("if-unmodified-since"), h("range")].join("\n") + "\n" + ms + resource;
  return crypto.createHmac("sha256", AZ.key).update(sts, "utf8").digest("base64") === m[2] ? null : "bad shared key";
}
function azure(req, res) {
  const u = new URL(req.url, "http://x");
  cors(res, true);
  if (req.method === "OPTIONS") return res.writeHead(204).end();
  const why = azVerify(req, u);
  const [, account, container, ...rest] = u.pathname.split("/");
  const blob = rest.map(decodeURIComponent).join("/");
  log({ srv: "azure", m: req.method, path: u.pathname, comp: u.searchParams.get("comp"), auth: why ?? "ok" });
  if (why) return deny(res, 403, "AuthenticationFailed");
  if (account !== AZ.account || container !== "bim") return deny(res, 404, "ContainerNotFound");
  if (!blob && u.searchParams.get("comp") === "list") {
    const prefix = u.searchParams.get("prefix") ?? "";
    const items = walk(path.join(root, container)).filter((o) => o.key.startsWith(prefix));
    res.writeHead(200, { "Content-Type": "application/xml" });
    return res.end(`<?xml version="1.0" encoding="utf-8"?><EnumerationResults><Blobs>${items.map((o) => `<Blob><Name>${o.key}</Name><Properties><Content-Length>${o.size}</Content-Length></Properties></Blob>`).join("")}</Blobs><NextMarker /></EnumerationResults>`);
  }
  const f = fileOf(`${container}/${blob}`);
  if (!f) return deny(res, 404, "BlobNotFound");
  sendFile(req, res, f);
}

/** A presigned GET URL for s3 key, as the AWS SDKs make it (only "host" signed). */
export function presign(base, bucket, key, seconds = 900) {
  const now = new Date().toISOString().replace(/[-:]|\.\d{3}/g, "");
  const date = now.slice(0, 8);
  const u = new URL(`${base}/${bucket}/${key.split("/").map((s) => enc(s)).join("/")}`);
  const q = { "X-Amz-Algorithm": "AWS4-HMAC-SHA256", "X-Amz-Credential": `${S3.id}/${date}/${S3.region}/s3/aws4_request`, "X-Amz-Date": now, "X-Amz-Expires": String(seconds), "X-Amz-SignedHeaders": "host" };
  for (const [k, v] of Object.entries(q)) u.searchParams.set(k, v);
  const creq = ["GET", u.pathname, canonicalQuery(u), `host:${u.host}\n`, "host", "UNSIGNED-PAYLOAD"].join("\n");
  const sts = ["AWS4-HMAC-SHA256", now, `${date}/${S3.region}/s3/aws4_request`, sha256(creq)].join("\n");
  u.searchParams.set("X-Amz-Signature", hmac(sigKey(date, S3.region), sts).toString("hex"));
  return u.toString();
}

/** Start the four servers; resolves with a function that stops them. */
export async function start(storeRoot, requestLog) {
  root = path.resolve(storeRoot);
  logFile = requestLog;
  const servers = [[vps(true), 9100], [vps(false), 9101], [s3, 9200], [azure, 9300]].map(([h, port]) => {
    const s = http.createServer(h);
    return new Promise((ok, fail) => s.once("error", fail).listen(port, "127.0.0.1", () => ok(s)));
  });
  const up = await Promise.all(servers);
  return () => Promise.all(up.map((s) => new Promise((ok) => { s.closeAllConnections?.(); s.close(ok); })));
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const [storeRoot, requestLog] = process.argv.slice(2);
  if (!storeRoot) {
    console.error("usage: node storage-mock.mjs <storeRoot> [requests.jsonl]");
    process.exit(2);
  }
  await start(storeRoot, requestLog);
  console.log("mock storage up: vps :9100, vps-nocors :9101, s3 :9200, azure :9300");
}
