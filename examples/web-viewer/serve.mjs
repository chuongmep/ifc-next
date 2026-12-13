// Serve the repository for the web viewer, cross-origin isolated so the
// threaded module (all cores) can run:
//
//   node examples/web-viewer/serve.mjs [port]      # then open http://localhost:8080/
//
// The isolation headers (COOP same-origin, COEP require-corp) are what any
// host needs to send for threads; without them the viewer still works, on one core.
//
// The page loads the published package @chuongmep/ifcnext-web from a CDN. When this
// repository's bindings/web is built (bindings/web/build.ps1), the page uses it
// instead, so changes to the viewer show at once; --cdn keeps the published one.
import { createServer } from "node:http";
import { createReadStream, existsSync, readFileSync, statSync } from "node:fs";
import { extname, join, normalize, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(fileURLToPath(new URL("../..", import.meta.url)));
const args = process.argv.slice(2);
const port = Number(args.find((a) => /^\d+$/.test(a)) ?? process.env.PORT ?? 8080);
const local = !args.includes("--cdn") && existsSync(join(root, "bindings/web/ifcnext.wasm"));
const page = join(root, "examples/web-viewer/index.html");
const CDN = /https:\/\/cdn\.jsdelivr\.net\/npm\/@chuongmep\/ifcnext-web@[^/]+\//g;
const types = {
  ".html": "text/html; charset=utf-8", ".js": "text/javascript; charset=utf-8", ".mjs": "text/javascript; charset=utf-8",
  ".wasm": "application/wasm", ".json": "application/json", ".css": "text/css", ".svg": "image/svg+xml",
  ".ifc": "application/octet-stream", ".gz": "application/gzip", ".md": "text/plain; charset=utf-8",
};
const isolation = {
  "Cross-Origin-Opener-Policy": "same-origin",
  "Cross-Origin-Embedder-Policy": "require-corp",
  "Cross-Origin-Resource-Policy": "same-origin",
};

createServer((req, res) => {
  let path;
  try {
    path = decodeURIComponent(new URL(req.url, "http://x").pathname);
  } catch {
    // a malformed URL (`/%E0%A4%A`): answered, not a crash of the server
    res.writeHead(400, { "Content-Type": "text/plain" });
    return res.end("bad request");
  }
  if (path === "/") {
    res.writeHead(302, { Location: "/examples/web-viewer/" });
    return res.end();
  }
  let file = normalize(join(root, path));
  if (file !== root && !file.startsWith(root + sep)) {
    res.writeHead(403);
    return res.end();
  }
  try {
    if (statSync(file).isDirectory()) file = join(file, "index.html");
    if (local && file === page) {
      const html = readFileSync(file, "utf8").replace(CDN, "/bindings/web/");
      res.writeHead(200, { "Content-Type": types[".html"], "Cache-Control": "no-cache", ...isolation });
      return res.end(req.method === "HEAD" ? undefined : html);
    }
    const { size, mtime } = statSync(file);
    res.writeHead(200, {
      "Content-Type": types[extname(file)] ?? "application/octet-stream", "Content-Length": size, "Cache-Control": "no-cache",
      // what a cache needs to know the file has not changed, without downloading it
      "Last-Modified": mtime.toUTCString(), ETag: `"${size.toString(16)}-${mtime.getTime().toString(16)}"`, ...isolation,
    });
    if (req.method === "HEAD") return res.end();
    createReadStream(file, { highWaterMark: 1 << 20 }).pipe(res); // big reads: several times faster for large models
  } catch {
    res.writeHead(404, isolation);
    res.end("not found");
  }
}).listen(port, "127.0.0.1", () => console.log(`ifcnext viewer: http://localhost:${port}/ (${local ? "bindings/web of this repository" : "@chuongmep/ifcnext-web from the CDN"})`));
