// node --test bindings/web/test.mjs   (after ./build.sh or ./build.ps1)
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { existsSync } from "node:fs";
import { load, Ifcnext, IfcError, decodeChunk } from "./ifcnext.js";
import { consoleCommands, parseQuery } from "./viewer/core/console.js";

const here = new URL(".", import.meta.url);
const ifc = await load(readFileSync(new URL("ifcnext.wasm", here)));
const bytes = (name) => readFileSync(new URL(`../../crates/ifcnext-core/tests/data/${name}`, here));

test("meshes: every product has triangles, indices stay in their batch", () => {
  const m = ifc.open(bytes("wall_opening.ifc"));
  const g = m.meshes();
  assert.ok(g.products.length > 0);
  for (const [i, b] of g.batches.entries()) {
    const nv = b.positions.length / 3;
    assert.equal(b.colors.length, nv * 4, `batch ${i} colors`);
    for (const k of b.indices) assert.ok(k < nv);
  }
  const tris = g.products.flatMap((p) => p.ranges).filter((r) => r[0] === 0).reduce((a, r) => a + r[4], 0);
  assert.equal(tris, g.batches[0].indices.length / 3);
  m.close();
});

test("types filter, properties, queries", () => {
  const m = ifc.open(bytes("wall_opening.ifc"));
  const g = m.meshes({ types: ["IfcWall"] });
  assert.ok(g.products.every((p) => p.type.startsWith("IFCWALL")));
  const p = m.properties(g.products[0].id);
  assert.equal(p.entity.id, g.products[0].id);
  assert.ok(m.count({ types: ["IfcWall"] }).count >= 1);
  // a list may be one comma-separated string; other types are refused
  assert.deepEqual(m.meshes({ types: "IfcWall" }).products, g.products);
  assert.ok(m.count({ types: "IfcWall" }).count < m.count().count);
  assert.throws(() => m.meshes({ types: 5 }), (e) => e instanceof IfcError && e.code === "bad_request");
  assert.equal(m.info().schema, "IFC4");
  m.close();
});

test("tree: the spatial structure, the walls inside it", () => {
  const m = ifc.open(bytes("wall_opening.ifc"));
  const roots = m.tree();
  assert.equal(roots.length, 1);
  assert.equal(roots[0].type, "IFCPROJECT");
  const all = [];
  const walk = (n) => {
    for (const k of ["id", "type", "name", "guid", "children"]) assert.ok(k in n, k);
    all.push(n);
    n.children.forEach(walk);
  };
  walk(roots[0]);
  const walls = m.meshes({ types: ["IfcWall"] }).products.map((p) => p.id);
  for (const id of walls) assert.ok(all.some((n) => n.id === id), `wall #${id} in the tree`);
  m.close();
});

test("light: the model without geometry answers the same", () => {
  for (const name of ["wall_opening.ifc", "geometry.ifc", "ifc2x3_feet.ifc"]) {
    const m = ifc.open(bytes(name)), { ifc: small, info, leftOut } = m.light();
    assert.ok(small.length < bytes(name).length && leftOut.length > 0, name);
    assert.deepEqual(info, m.info());
    const l = ifc.open(small);
    for (const ask of [(x) => x.tree(), (x) => x.elements(), (x) => x.group({ by: ["type", "storey"] }), (x) => x.units([]), (x) => x.elements().map((e) => x.properties(e.id))]) assert.deepEqual(ask(l), ask(m), name);
    for (const t of leftOut) assert.equal(l.count({ types: [t] }).count, 0);
    l.close();
    m.close();
  }
});

test("elements: flat records with the chosen fields", () => {
  const m = ifc.open(bytes("wall_opening.ifc"));
  const recs = m.elements({ types: ["IfcWall"], select: ["id", "storey", "Pset_WallCommon.FireRating", "material"] });
  assert.equal(recs.length, 1);
  assert.deepEqual(Object.keys(recs[0]), ["id", "storey", "Pset_WallCommon.FireRating", "material"]);
  assert.equal(recs[0].storey, "Level 1");
  assert.equal(recs[0]["Pset_WallCommon.FireRating"], "REI60");
  assert.equal(m.elements({ where: ["Pset_WallCommon.IsExternal=true"], select: ["id"] }).length, 1);
  assert.ok(m.elements({ select: ["id"] }).length >= 2);
  // units: of the project, of a field, of a product's values
  const u = m.units(["Qto_WallBaseQuantities.Length", "Pset_WallCommon.FireRating"]);
  assert.equal(typeof u.project, "object");
  assert.ok(!("Pset_WallCommon.FireRating" in u.fields), "a label has no unit");
  const p = m.properties(recs[0].id);
  assert.equal(typeof p.units, "object");
  if (u.project.LENGTHUNIT) assert.equal(p.units.Qto_WallBaseQuantities?.Length, u.project.LENGTHUNIT);
  m.close();
});

test("validate: rules, formulas and their check", () => {
  const m = ifc.open(bytes("wall_opening.ifc"));
  const r = m.validate(["IfcWall: [Pset_WallCommon.FireRating] =~ '^REI\\d+$'", { id: "T", types: "IfcWall", check: "[Tag] is not null", message: "{[Name]} has no tag" }]);
  assert.equal(r.ok, false);
  assert.equal(r.rules[0].status, "passed");
  assert.equal(r.rules[1].failures[0].message, "Wall 'A' has no tag");
  assert.equal(m.validate("IfcWall: true", { format: "csv" }).text.split("\n")[0], "rule,severity,id,guid,type,name,result,message");
  assert.equal(m.evaluate("upper([Name])", { types: ["IfcWall"] }).values[0].value, "WALL 'A'");
  assert.throws(() => m.validate(["IfcWall: [Name] =="]), (e) => e instanceof IfcError && e.code === "bad_request");
  assert.deepEqual(ifc.checkFormula("[A] > 1"), { ok: true, fields: ["A"] });
  assert.match(ifc.checkFormula("lenn(1)").problem.message, /did you mean "len"/);
  assert.ok(ifc.checkFormula().functions.includes("regex_replace"));
  m.close();
});

test("errors are IfcError with a code", () => {
  assert.throws(() => ifc.open(new TextEncoder().encode("not an ifc")), (e) => e instanceof IfcError && e.code === "ifc");
  const m = ifc.open(bytes("geometry.ifc"));
  assert.throws(() => m._call("entities"), (e) => e.code === "bad_request");
  assert.throws(() => m.elements({ where: ["no operator"] }), (e) => e.code === "bad_request");
  m.close();
  assert.throws(() => m.info(), (e) => e.code === "bad_handle");
});

test("convert: tables, Excel, SQLite, Parquet, XER and 3D as bytes", () => {
  const m = ifc.open(bytes("wall_opening.ifc"));
  const ascii = (d, n) => String.fromCharCode(...d.subarray(0, n));
  const csv = m.convert("csv", { types: ["IfcWall"], select: ["id", "name", "Pset_WallCommon.FireRating"] });
  assert.equal(new TextDecoder().decode(csv.data), "id,name,Pset_WallCommon.FireRating\r\n100,Wall 'A',REI60\r\n");
  assert.deepEqual(csv.report.files, []);
  assert.equal(csv.report.bytes, csv.data.length);
  assert.deepEqual(csv.report.tables, [{ name: "elements", rows: 1, columns: 3 }]);
  assert.equal(ascii(m.convert("xlsx").data, 2), "PK");
  const db = m.convert("sqlite");
  assert.equal(ascii(db.data, 16), "SQLite format 3\0");
  assert.deepEqual(db.report.tables.map((t) => t.name), ["elements", "properties", "tree", "model"]);
  assert.equal(ascii(m.convert("parquet", { tables: ["elements"] }).data, 4), "PAR1");
  assert.deepEqual(m.convert("xer", { activities: "elements" }).report.tables.map((t) => t.name), ["CALENDAR", "PROJECT", "PROJWBS", "TASK", "TASKPRED"]);
  assert.throws(() => m.convert("xer"), (e) => e.code === "bad_request");
  const glb = m.convert("glb", { center: true });
  assert.equal(ascii(glb.data, 4), "glTF");
  assert.equal(glb.report.geometry.products, 2);
  assert.ok(JSON.parse(new TextDecoder().decode(m.convert("gltf").data)).buffers[0].uri.startsWith("data:"));
  assert.match(new TextDecoder().decode(m.convert("usd").data), /^#usda 1\.0/);
  // two files or a database engine: not in memory; and no paths here
  assert.throws(() => m.convert("obj"), (e) => e.code === "bad_request");
  assert.throws(() => m.convert("duckdb"), (e) => e.code === "bad_request");
  assert.throws(() => m.convert("nope"), (e) => e.code === "bad_request");
  // an output is ignored by the JS side, refused by the module
  assert.equal(m.convert("csv", { output: "x.csv" }).report.format, "csv");
  const fs = ifc.convertFormats();
  for (const n of ["csv", "xlsx", "sqlite", "parquet", "duckdb", "xer", "obj", "glb", "gltf", "usd"]) assert.ok(fs.some((f) => f.name === n), n);
  assert.equal(fs.find((f) => f.name === "obj").bytes, false);
  m.close();
});

/** Every chunk of a stream, decoded, checked for consistency. */
function streamAll(m, opts = {}, budget = 50) {
  const info = m.streamBegin(opts);
  const ids = [], keys = new Set();
  let triangles = 0, instances = 0;
  for (let raw; (raw = m.streamNext(budget)); ) {
    const c = decodeChunk(raw), p = c.products;
    for (const [bi, b] of c.batches.entries()) {
      const nv = b.positions.length / 3;
      assert.equal(b.colors.length, nv * 4);
      for (const k of b.indices) assert.ok(k < nv, "index inside its batch");
      // product ranges tile the batch
      let tn = 0;
      for (let r = 0; r < p.count; r++) tn += p.ranges[r * 8 + bi * 4 + 3];
      assert.equal(tn, b.indices.length / 3);
      triangles += tn;
    }
    for (const g of c.geometries) {
      assert.ok(!keys.has(g.key), "a shared geometry is sent once");
      keys.add(g.key);
    }
    for (let i = 0; i < c.instances.count; i++) {
      assert.ok(keys.has(c.instances.keys[i]), "an instance draws a geometry already sent");
      assert.ok(c.instances.products[i] < p.count);
    }
    instances += c.instances.count;
    for (let r = 0; r < p.count; r++) {
      ids.push(p.ids[r]);
      assert.ok(p.typeNames[p.type[r]].startsWith("IFC"));
    }
    assert.ok(c.progress[0] <= c.progress[1]);
  }
  return { info, ids: ids.sort((a, b) => a - b), triangles, instances, geometries: keys.size };
}

test("stream: chunks cover the products of meshes(), once each", () => {
  const m = ifc.open(bytes("geometry.ifc"));
  const whole = m.meshes();
  const s = streamAll(m, { instancing: 0 });
  assert.deepEqual(s.ids, whole.products.map((p) => p.id).sort((a, b) => a - b));
  assert.equal(s.triangles, whole.batches.reduce((a, b) => a + b.indices.length / 3, 0));
  assert.equal(s.instances, 0);
  assert.equal(s.info.products, s.ids.length);
  // sharing every mapped representation draws some products as instances
  const shared = streamAll(m, { instancing: 1 });
  assert.deepEqual(shared.ids, s.ids);
  assert.ok(shared.instances > 0 && shared.geometries > 0);
  assert.equal(m.streamNext(), null, "the stream ends");
  m.close();
});

test("stream: skip resumes after the products already done; bounds hold every vertex", async () => {
  const { chunkMeta } = await import("./ifcnext-worker.js");
  const m = ifc.open(bytes("geometry.ifc"));
  // the products in stream order; skip leaves out the first ones
  const order = (opts) => {
    m.streamBegin(opts);
    const ids = [];
    for (let raw; (raw = m.streamNext(1)); ) {
      const p = decodeChunk(raw).products;
      for (let r = 0; r < p.count; r++) ids.push(p.ids[r]);
    }
    return ids;
  };
  const all = order({ instancing: 1 });
  assert.ok(all.length > 5);
  assert.deepEqual(order({ instancing: 1, skip: 5 }), all.slice(5));
  assert.deepEqual(order({ instancing: 1, skip: all.length + 3 }), []);
  m.streamBegin({ instancing: 1 });
  const shared = new Map();
  for (let raw; (raw = m.streamNext(1)); ) {
    const c = decodeChunk(raw), meta = chunkMeta(raw.slice().buffer);
    assert.equal(typeof c.rank, "number");
    assert.deepEqual(meta.bounds, c.bounds);
    const [lo, hi] = c.bounds;
    const inside = (x, y, z) => [x, y, z].every((v, k) => v >= lo[k] - 1e-3 && v <= hi[k] + 1e-3);
    for (const b of c.batches) {
      if (b.quant) continue;
      for (let i = 0; i < b.positions.length; i += 3) assert.ok(inside(...b.positions.subarray(i, i + 3)), "a vertex inside the bounds");
    }
    for (const g of c.geometries) shared.set(g.key, g);
    for (let i = 0; i < c.instances.count; i++) {
      const g = shared.get(c.instances.keys[i]), mx = c.instances.matrices.subarray(i * 16, i * 16 + 16);
      if (g.quant) continue;
      for (let v = 0; v < g.positions.length; v += 3) {
        const [x, y, z] = g.positions.subarray(v, v + 3);
        assert.ok(inside(mx[0] * x + mx[4] * y + mx[8] * z + mx[12], mx[1] * x + mx[5] * y + mx[9] * z + mx[13], mx[2] * x + mx[6] * y + mx[10] * z + mx[14]), "an instance inside the bounds");
      }
    }
  }
  m.close();
});

test("openStream reads a stream of known size, and refuses a wrong size", async () => {
  const b = new Blob([bytes("geometry.ifc")]);
  const m = await ifc.openStream(b.stream(), b.size, () => {});
  assert.equal(m.info().schema, ifc.open(bytes("geometry.ifc")).info().schema);
  m.close();
  await assert.rejects(ifc.openStream(b.stream(), b.size + 1));
  await assert.rejects(ifc.openStream(b.stream(), b.size - 1));
});

test("chunkMeta: shared geometries a tile uses but does not define", async () => {
  const { chunkMeta } = await import("./ifcnext-worker.js");
  const m = ifc.open(bytes("geometry.ifc"));
  m.streamBegin({ instancing: 1 });
  const defined = new Set();
  for (let raw; (raw = m.streamNext(1)); ) {
    const meta = chunkMeta(raw.slice().buffer), c = decodeChunk(raw);
    for (const k of meta.uses) assert.ok(defined.has(k) && !meta.defines.includes(k), "used from an earlier tile");
    for (const k of meta.defines) defined.add(k);
    for (let i = 0; i < c.instances.count; i++) assert.ok(defined.has(c.instances.keys[i]));
  }
  m.close();
});

const mt = new URL("ifcnext-mt.wasm", here);
test("threaded module: same stream as the plain one", { skip: !existsSync(mt) && "ifcnext-mt.wasm not built" }, async () => {
  const ifc4 = await load(readFileSync(mt), { threads: 4 });
  assert.equal(ifc4.threads, 4);
  for (const name of ["geometry.ifc", "wall_opening.ifc"]) {
    const a = ifc.open(bytes(name)), b = ifc4.open(bytes(name));
    const sa = streamAll(a, { instancing: 1 }), sb = streamAll(b, { instancing: 1 });
    assert.deepEqual(sb.ids, sa.ids, name);
    assert.equal(sb.triangles, sa.triangles, name);
    assert.equal(sb.instances, sa.instances, name);
    assert.deepEqual(b.properties(sa.ids[0]), a.properties(sa.ids[0]));
    a.close();
    b.close();
  }
});

test("openBlob reads a Blob, and a gzip one", async () => {
  const raw = bytes("wall_opening.ifc");
  const a = await ifc.openBlob(new Blob([raw]));
  const gz = await new Response(new Blob([raw]).stream().pipeThrough(new CompressionStream("gzip"))).blob();
  const b = await ifc.openBlob(gz);
  assert.deepEqual(b.info(), a.info());
  a.close();
  b.close();
});

// ---------------------------------------------------------------- bytes in pieces, plain or gzip

const gzipOf = async (b) => new Uint8Array(await new Response(new Blob([b]).stream().pipeThrough(new CompressionStream("gzip"))).arrayBuffer());
/** A stream handing `b` over in pieces of `n` bytes. */
const piecesOf = (b, n) => new ReadableStream({
  start(c) {
    for (let i = 0; i < b.length; i += n) c.enqueue(b.slice(i, i + n));
    c.close();
  },
});
const walls = (m) => m.count({ types: ["IfcWall"] }).count;

test("openStream and openBlob: plain or gzip, known size or not, told by the bytes", async () => {
  const plain = bytes("wall_opening.ifc"), packed = await gzipOf(plain);
  const want = walls(ifc.open(plain));
  const cases = [
    ["blob plain", () => ifc.openBlob(new Blob([plain]))],
    ["blob gzip", () => ifc.openBlob(new Blob([packed]))],
    ["stream plain, size", () => ifc.openStream(piecesOf(plain, 7), plain.length)],
    ["stream plain, no size", () => ifc.openStream(piecesOf(plain, 1000))],
    ["stream gzip, size", () => ifc.openStream(piecesOf(packed, 5), packed.length)],
    ["stream gzip, no size", () => ifc.openStream(piecesOf(packed, 1))],
    ["gzip, hint too small", () => ifc.openStream(piecesOf(packed, 64), 0, null, { unpackedSize: () => packed.length + 1 })],
    ["gzip, hint too big", () => ifc.openStream(piecesOf(packed, 64), 0, null, { unpackedSize: async () => 10 * plain.length })],
    // two gzip members (cat a.gz b.gz): the size in the trailer is the last one's
    ["gzip, two members", async () => {
      const half = plain.length >> 1;
      const two = new Uint8Array([...(await gzipOf(plain.slice(0, half))), ...(await gzipOf(plain.slice(half)))]);
      return ifc.openBlob(new Blob([two]));
    }],
  ];
  for (const [name, open] of cases) {
    const m = await open();
    assert.equal(walls(m), want, name);
    m.close();
  }
  // onChunk sees the bytes as they came (packed), in order, and may take them away
  const seen = [];
  const m = await ifc.openStream(piecesOf(packed, 100), packed.length, (p, n) => {
    seen.push(n);
    structuredClone(p.buffer, { transfer: [p.buffer] });
  });
  assert.equal(seen.at(-1), packed.length);
  assert.equal(walls(m), want);
  m.close();
});

test("openStream indexes a large model on the way: same model as open()", async () => {
  // about 20 MB, so that indexing runs before the last byte; strings and
  // comments hold ";\n#" that look like statement starts
  const text = new TextDecoder().decode(bytes("wall_opening.ifc"));
  const end = text.lastIndexOf("ENDSEC;");
  const extra = [];
  for (let i = 0; i < 400_000; i++) {
    const id = 1_000_000 + i;
    if (i % 97 === 0) extra.push(`#${id}=IFCPROPERTYSINGLEVALUE('a;\n#${id + 1}=FAKE(',$,IFCLABEL('x'),$);\n`);
    else if (i % 89 === 0) extra.push(`/* ;\n#${id}=PHANTOM(); */\n`);
    else extra.push(`#${id}=IFCCARTESIANPOINT((${i}.,2.,3.));\n`);
  }
  const big = new TextEncoder().encode(text.slice(0, end) + extra.join("") + text.slice(end));
  assert.ok(big.length > 16 << 20);
  const want = ifc.open(big);
  const info = want.info();
  const probe = { ids: [1_000_000, 1_000_001, 1_000_097, 1_000_098, 1_399_999] };
  const got = want._call("get", probe);
  want.close();
  const packed = await gzipOf(big);
  const libs = [["plain module", ifc]];
  if (existsSync(mt)) libs.push(["threaded module", await load(readFileSync(mt), { threads: 4 })]);
  for (const [lib, l] of libs) {
    for (const [name, open] of [
      ["plain, size", () => l.openStream(piecesOf(big, 65536), big.length)],
      ["plain, no size", () => l.openStream(piecesOf(big, 1 << 20))],
      ["gzip", () => l.openBlob(new Blob([packed]))],
    ]) {
      const m = await open();
      assert.deepEqual(m.info(), info, `${lib}, ${name}`);
      assert.deepEqual(m._call("get", probe), got, `${lib}, ${name}`);
      m.close();
    }
  }
});

test("openStream: cut short, too long, damaged gzip, not IFC: errors, nothing kept", async () => {
  const plain = bytes("wall_opening.ifc"), packed = await gzipOf(plain);
  await assert.rejects(ifc.openStream(piecesOf(plain, 100), plain.length + 1), /read \d+ of/);
  await assert.rejects(ifc.openStream(piecesOf(plain, 100), plain.length - 1), /more than/);
  await assert.rejects(ifc.openStream(piecesOf(packed.slice(0, packed.length >> 1), 50)));
  const bad = packed.slice();
  for (let i = 12; i < 40; i++) bad[i] ^= 0x5a;
  await assert.rejects(ifc.openStream(piecesOf(bad, 50)));
  await assert.rejects(ifc.openStream(piecesOf(new TextEncoder().encode("not an ifc"), 3)), (e) => e.code === "ifc");
  // memory comes back: the same failures many times do not grow the module
  const before = ifc.x.memory.buffer.byteLength;
  for (let i = 0; i < 50; i++) await assert.rejects(ifc.openStream(piecesOf(bad, 50)));
  assert.equal(ifc.x.memory.buffer.byteLength, before);
});

/** A zip archive of `files` ([name, bytes, method = 8]), as programs write it: sizes in the table at the end only. */
async function zipOf(files, { comment = "", flags = 8 } = {}) {
  const le = (n, v) => Array.from({ length: n }, (_, i) => Math.floor(v / 256 ** i) & 255);
  const parts = [], table = [];
  let at = 0;
  for (const [name, data, method = 8] of files) {
    const n = new TextEncoder().encode(name);
    const packed = method === 8 ? new Uint8Array(await new Response(new Blob([data]).stream().pipeThrough(new CompressionStream("deflate-raw"))).arrayBuffer()) : data;
    const head = [...le(2, 20), ...le(2, flags), ...le(2, method), ...le(8, 0)];
    parts.push(new Uint8Array([0x50, 0x4b, 3, 4, ...head, ...le(8, 0), ...le(2, n.length), ...le(2, 3), ...n, 1, 2, 3]), packed);
    table.push(0x50, 0x4b, 1, 2, ...le(2, 20), ...head, ...le(4, packed.length), ...le(4, data.length), ...le(2, n.length), ...le(14, 0).slice(0, 12), ...le(4, at), ...n);
    at += 30 + n.length + 3 + packed.length;
  }
  const c = new TextEncoder().encode(comment);
  const end = [0x50, 0x4b, 5, 6, ...le(4, 0), ...le(2, files.length), ...le(2, files.length), ...le(4, table.length), ...le(4, at), ...le(2, c.length), ...c];
  return new Uint8Array(await new Blob([...parts, new Uint8Array(table), new Uint8Array(end)]).arrayBuffer());
}

test("a zip archive (.ifczip): the first .ifc in it is opened, from a file or a stream", async () => {
  const plain = bytes("wall_opening.ifc"), text = new TextEncoder().encode("hello");
  const want = walls(ifc.open(plain));
  const zip = await zipOf([["readme.txt", text], ["__MACOSX/._house.ifc", text], ["models/House.IFC", plain], ["b.ifc", text]], { comment: "made by a test" });
  for (const [name, open] of [
    ["blob", () => ifc.openBlob(new Blob([zip]))],
    ["blob, not packed", async () => ifc.openBlob(new Blob([await zipOf([["a.ifc", plain, 0]])]))],
    ["stream, size", () => ifc.openStream(piecesOf(zip, 1000), zip.length)],
    ["stream, tiny pieces", () => ifc.openStream(piecesOf(zip, 3))],
    ["maxBytes", () => ifc.openBlob(new Blob([zip]), { maxBytes: plain.length })],
  ]) {
    const m = await open();
    assert.equal(walls(m), want, name);
    m.close();
  }
  // onChunk may take the pieces away, and sees all of them
  let seen = 0;
  const m = await ifc.openStream(piecesOf(zip, 500), zip.length, (p, n) => {
    seen = n;
    structuredClone(p.buffer, { transfer: [p.buffer] });
  });
  assert.equal(seen, zip.length);
  assert.equal(walls(m), want);
  m.close();
  const says = (re) => (e) => e instanceof IfcError && e.code === "ifc" && re.test(e.message);
  const blob = async (...a) => ifc.openBlob(new Blob([await zipOf(...a)]));
  await assert.rejects(blob([["a.txt", text]]), says(/no .ifc file .* only a.txt/));
  await assert.rejects(blob([["a.ifc", plain]], { flags: 9 }), says(/a.ifc .* encrypted/));
  await assert.rejects(blob([["a.ifc", plain, 12]]), says(/method 12/));
  await assert.rejects(ifc.openBlob(new Blob([zip.slice(0, zip.length >> 1)])), says(/cut short/));
  await assert.rejects(ifc.openStream(piecesOf(zip.slice(0, 40), 9)), says(/cut short/));
  await assert.rejects(ifc.openBlob(new Blob([zip]), { maxBytes: plain.length - 1 }), (e) => e.code === "too_large");
  const bomb = await zipOf([["a.ifc", new Uint8Array(64 << 20).fill(32)]]);
  await assert.rejects(ifc.openStream(piecesOf(bomb, 1 << 16), 0, null, { maxBytes: 1 << 20 }), (e) => e.code === "too_large");
});

// ---------------------------------------------------------------- limits and failures

const tooLarge = (e) => e instanceof IfcError && e.code === "too_large";

test("maxBytes: a larger model, plain or unpacked from gzip, is refused as too_large", async () => {
  const plain = bytes("wall_opening.ifc"), packed = await gzipOf(plain);
  const n = plain.length, want = walls(ifc.open(plain));
  for (const [name, open] of [
    ["open", (maxBytes) => ifc.open(plain, { maxBytes })],
    ["blob plain", (maxBytes) => ifc.openBlob(new Blob([plain]), { maxBytes })],
    ["blob gzip", (maxBytes) => ifc.openBlob(new Blob([packed]), { maxBytes })],
    ["stream plain, size", (maxBytes) => ifc.openStream(piecesOf(plain, 100), n, null, { maxBytes })],
    ["stream gzip, no size", (maxBytes) => ifc.openStream(piecesOf(packed, 100), 0, null, { maxBytes })],
  ]) {
    for (const max of [n, 0, 10 * n]) {
      const m = await open(max);
      assert.equal(walls(m), want, `${name}, maxBytes ${max}`);
      m.close();
    }
    await assert.rejects(async () => open(n - 1), tooLarge, name);
  }
  // a gzip bomb: 64 MB that pack to a few dozen KB, refused once 1 MB is in,
  // without reserving what its trailer announces
  const bomb = await gzipOf(new Uint8Array(64 << 20).fill(32));
  assert.ok(bomb.length < 1 << 20);
  const before = ifc.x.memory.buffer.byteLength;
  await assert.rejects(ifc.openBlob(new Blob([bomb]), { maxBytes: 1 << 20 }), tooLarge);
  assert.ok(ifc.x.memory.buffer.byteLength - before <= 8 << 20, "no memory reserved for the announced size");
});

test("a huge size hint or allocation is an IfcError, never a trap", async () => {
  // more than wasm32 can hold: null, not a trap
  assert.equal(ifc.x.ifc_alloc(0xffff_fff0) >>> 0, 0);
  assert.throws(() => ifc._alloc(2 ** 32), tooLarge);
  // a gzip trailer may claim up to 4 GB: the reservation stays within one
  // block, and when even that is not free the bytes are gathered as they come
  const plain = bytes("wall_opening.ifc"), packed = await gzipOf(plain);
  const asked = [];
  const spy = new Ifcnext({
    ...ifc.x,
    ifc_alloc: (n) => {
      asked.push(n >>> 0);
      return (n >>> 0) > 64 << 20 ? 0 : ifc.x.ifc_alloc(n);
    },
  });
  const m = await spy.openStream(piecesOf(packed, 64), 0, null, { unpackedSize: () => 0xffff_ffff });
  assert.equal(walls(m), walls(ifc.open(plain)));
  m.close();
  assert.ok(Math.max(...asked) <= 2 ** 31 - 65536, `asked for ${Math.max(...asked)} bytes`);
  assert.ok(asked.some((n) => n > 64 << 20), "the hint was tried first");
  assert.equal(spy.broken, null);
  assert.equal(ifc.broken, null);
});

test("after a trap the instance is broken: every later call is an IfcError", async () => {
  const lone = await load(readFileSync(new URL("ifcnext.wasm", here)));
  const m = lone.open(bytes("wall_opening.ifc"));
  assert.ok(walls(m) >= 1);
  // a length no allocation can have: the module panics, which traps in wasm
  assert.throws(() => lone.x.ifc_realloc(8, 0xffff_ffff, 16), (e) => e instanceof IfcError && e.code === "panic" && e.cause instanceof WebAssembly.RuntimeError);
  assert.ok(lone.broken);
  assert.throws(() => m.info(), (e) => e instanceof IfcError && e.code === "panic" && /load it again/.test(e.message));
  assert.throws(() => lone.open(bytes("wall_opening.ifc")), (e) => e.code === "panic");
  await assert.rejects(lone.openBlob(new Blob([bytes("wall_opening.ifc")])), (e) => e.code === "panic");
  // other instances go on
  const other = ifc.open(bytes("wall_opening.ifc"));
  assert.ok(walls(other) >= 1);
  other.close();
});

test("diagnostics: version, platform, recent log records and the last error; nothing of the model", async () => {
  const lib = await load(readFileSync(new URL("ifcnext.wasm", here)));
  const d = lib.diagnostics();
  for (const k of ["version", "abi", "host", "target", "build", "threads", "log", "env", "recent", "last_error"]) assert.ok(k in d, `${k} missing`);
  assert.equal(d.host, "wasm");
  assert.equal(d.abi, 1);
  assert.deepEqual(d.env, []);
  assert.ok(lib.version().static_ops.includes("diagnostics"));
  // a failed open is kept, with the time the page gave the module
  const broken = "ISO-10303-21;\nHEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('IFC4'));ENDSEC;\nDATA;\n#1=IFCWALL('secret-guid',\n";
  assert.throws(() => lib.open(new TextEncoder().encode(broken)), (e) => e.code === "ifc");
  const e = lib.diagnostics().last_error;
  assert.equal(e.op, "open");
  assert.equal(e.level, "error");
  assert.match(e.time, /^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}Z$/);
  assert.ok(Math.abs(Date.parse(e.time) - Date.now()) < 60_000, e.time);
  assert.ok(!JSON.stringify(lib.diagnostics({ recent: 500 })).includes("secret-guid"));
  assert.equal(lib.diagnostics({ recent: 1 }).recent.length, 1);
  assert.throws(() => lib.diagnostics({ recent: "all" }), (e) => e.code === "bad_request");
});

test("setLog and followLog: levels, and records handed over after each call", async () => {
  const lib = await load(readFileSync(new URL("ifcnext.wasm", here)));
  assert.equal(lib.setLog().level, "warn");
  assert.equal(lib.setLog({ level: "info" }).level, "info");
  assert.throws(() => lib.setLog({ level: "loud" }), (e) => e instanceof IfcError && e.code === "bad_request");
  // in memory only: no file, no stderr
  assert.throws(() => lib.setLog({ file: "x.log" }), (e) => e.code === "bad_request");
  assert.equal(lib.version().static_ops.join(), "version,log,diagnostics,convert,validate_check");
  const got = [];
  lib.followLog("debug", (r) => got.push(r));
  const m = lib.open(bytes("wall_opening.ifc"));
  assert.ok(m.count().count > 0);
  m.meshes();
  m.close();
  assert.ok(got.some((r) => r.op === "open" && r.level === "info" && r.message.startsWith("opened a model from memory")), JSON.stringify(got));
  assert.ok(got.some((r) => r.op === "count" && r.message === "count started"));
  assert.ok(got.some((r) => r.op === "meshes" && r.message.startsWith("meshes finished in")));
  // each record once, in order
  const seqs = got.map((r) => r.seq);
  assert.deepEqual(seqs, [...new Set(seqs)].sort((a, b) => a - b));
  // errors are handed over too, before the call throws
  assert.throws(() => m.info(), (e) => e.code === "bad_handle");
  assert.equal(got.at(-1).level, "warn");
  assert.equal(got.at(-1).op, "info");
  lib.followLog(null);
  const n = got.length;
  lib.open(bytes("wall_opening.ifc")).close();
  assert.equal(got.length, n);
});

test("load({log}) prints the module's log on the console", async () => {
  const lines = [];
  const saved = { info: console.info, debug: console.debug };
  console.info = console.debug = (s) => lines.push(s);
  try {
    const lib = await load(readFileSync(new URL("ifcnext.wasm", here)), { log: "info" });
    lib.open(bytes("wall_opening.ifc")).close();
  } finally {
    Object.assign(console, saved);
  }
  assert.ok(lines.some((l) => /^\[ifcnext\] INFO ifcnext::model \[open\] opened a model from memory/.test(l)), lines.join("\n"));
  assert.ok(!lines.some((l) => l.includes("DEBUG")), "info and above only");
});

test("console commands: parseQuery reads types, filters, text, ids and objects", () => {
  assert.deepEqual(parseQuery(["IfcWall,IfcSlab", "storey=Level 1", "door", 12, [13], { limit: 5 }]), {
    ids: [12, 13],
    query: { limit: 5, types: ["IfcWall", "IfcSlab"], where: ["storey=Level 1", "name~door"] },
    empty: false,
  });
  assert.deepEqual(parseQuery([{ id: 7, type: "IFCWALL" }]).ids, [7]); // a handle or a record
  assert.ok(parseQuery([]).empty);
});

test("console commands: find, count, group, select, props on a model", async () => {
  const m = ifc.open(bytes("wall_opening.ifc"));
  let selected = [];
  // the parts of a Viewer the commands use; the engine answers as the worker does
  const viewer = {
    model: {},
    engine: m,
    get selection() { return selected; },
    select(ids) { selected = [].concat(ids ?? []).map((id) => ({ id, type: "?" })); },
    properties: (id) => m.properties(id),
  };
  const c = consoleCommands(viewer, { quiet: true });
  const walls = await c.find("IfcWall");
  assert.ok(walls.length > 0 && walls.every((r) => r.type.startsWith("IFCWALL")));
  assert.equal(await c.count("IfcWall"), walls.length);
  const byType = await c.group("type");
  assert.ok(byType.some((r) => r.type === walls[0].type && r.count === walls.length));
  assert.deepEqual(await c.select("IfcWall"), walls.map((r) => r.id));
  assert.deepEqual(c.selected.map((h) => h.id), walls.map((r) => r.id));
  const props = await c.props();
  assert.equal(props.length, walls.length);
  assert.ok(props[0].entity);
  assert.ok(c.help().includes("find(...query)"));
  await assert.rejects(consoleCommands({ ...viewer, model: null }, { quiet: true }).find("IfcWall"), /no model/);
  m.close();
});

test("units: a field with values in euros and in dollars has none", () => {
  const m = ifc.open(new TextEncoder().encode(`ISO-10303-21;
HEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('IFC4'));ENDSEC;
DATA;
#1=IFCPROJECT('0000000000000000000001',$,'P',$,$,$,$,$,#2);
#2=IFCUNITASSIGNMENT((#3));
#3=IFCMONETARYUNIT('EUR');
#4=IFCMONETARYUNIT('USD');
#5=IFCPROPERTYSET('0000000000000000000005',$,'S',$,(#6,#7));
#6=IFCPROPERTYSINGLEVALUE('Price',$,IFCMONETARYMEASURE(5.),$);
#7=IFCPROPERTYSINGLEVALUE('Tax',$,IFCMONETARYMEASURE(1.),$);
#8=IFCPROPERTYSET('0000000000000000000008',$,'S',$,(#9));
#9=IFCPROPERTYSINGLEVALUE('Price',$,IFCMONETARYMEASURE(5.),#4);
ENDSEC;
END-ISO-10303-21;
`));
  assert.deepEqual(m.units(["S.Price", "s.price", "S.Tax"]).fields, { "S.Price": null, "s.price": null, "S.Tax": "EUR" });
  m.close();
});

test("viewer: a clash under a millimetre does not read as 0", async () => {
  const { fmtDist } = await import("./viewer/extensions/clash.js");
  const shown = [-0.12, -0.0003, -0.00001, 0, 0.0004, 0.00097, 0.035, 0.9996, -1.25].map((d) => fmtDist(d, "hard"));
  assert.deepEqual(shown, ["−120 mm", "−0.3 mm", "<0.1 mm", "0 mm", "0.4 mm", "1 mm", "35 mm", "1.00 m", "−1.25 m"]);
  assert.equal(fmtDist(0, "duplicate"), "=");
  assert.equal(fmtDist(null, "hard"), "–");
});

test("formatValue: a bounded value shows its range and its set point", async () => {
  const { formatValue } = await import("./viewer/core/dom.js");
  const show = (v, unit) => formatValue(v, { unit, plain: true });
  assert.equal(show({ upper: 3, lower: 1 }, "m"), "1 – 3 m");
  assert.equal(show({ upper: 3, lower: 1, set_point: 2 }, "m"), "1 – 3 (2) m");
  assert.equal(show({ upper: null, lower: null, set_point: 2 }, "m"), "2 m");
  assert.equal(show({ upper: null, lower: null }, "m"), "");
});

test("formatValue: a small number is not shown as 0, and copies are not rounded", async () => {
  const { formatValue } = await import("./viewer/core/dom.js");
  const show = (v, o) => formatValue(v, { locale: "en", ...o });
  assert.deepEqual([0.0004, 0.00012345, -0.05678, 0.12345, 1234.56789, 0].map((v) => show(v)), ["0.0004", "0.000123", "-0.0568", "0.123", "1,234.568", "0"]);
  assert.equal(show(0.0004, { unit: "m³/s" }), "0.0004 m³/s");
  // the table's CSV and what is copied: the value as it is
  assert.deepEqual([0.0004, 1234.56789, 0.1 + 0.2, 1e-9, 12345678901234567890].map((v) => show(v, { plain: true })), ["0.0004", "1234.56789", "0.3", "1e-9", "12345678901234567000"]);
  assert.equal(show(1234.56789, { plain: true, digits: 1 }), "1234.6");
});

test("several models in different units: no sum, each value with the unit of its model", async () => {
  const { ModelData } = await import("./viewer/core/models.js");
  const model = (prefix, length) => ifc.open(new TextEncoder().encode(`ISO-10303-21;
HEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('IFC4'));ENDSEC;
DATA;
#1=IFCPROJECT('1aS3BCk291UvhgP2a6eflL',$,'P',$,$,$,$,$,#2);
#2=IFCUNITASSIGNMENT((#3));
#3=IFCSIUNIT(*,.LENGTHUNIT.,${prefix},.METRE.);
#4=IFCWALL('2aS3BCk291UvhgP2a6eflL',$,'W',$,$,$,$,$,$);
#5=IFCPROPERTYSET('3aS3BCk291UvhgP2a6eflL',$,'S',$,(#6,#7));
#6=IFCPROPERTYSINGLEVALUE('Len',$,IFCLENGTHMEASURE(${length}),$);
#7=IFCPROPERTYSINGLEVALUE('N',$,IFCINTEGER(2),$);
#8=IFCRELDEFINESBYPROPERTIES('4aS3BCk291UvhgP2a6eflL',$,$,$,(#4),#5);
ENDSEC;
END-ISO-10303-21;
`));
  const mm = model(".MILLI.", "5000."), m = model("$", "5."), same = model("$", "7.");
  const open = (...engines) => new ModelData({ engine: engines[0], models: engines.map((engine, index) => ({ index, name: `${index}`, engine, ready: true })) });
  const q = { by: ["type"], types: ["IfcWall"], sum: ["S.Len", "S.N"] };
  assert.deepEqual((await open(mm, m).group(q)).rows[0].sums, [null, 4]);
  const summed = await open(m, same).group(q);
  assert.deepEqual([summed.rows[0].sums, summed.sum], [[12, 4], ["S.Len", "S.N"]]);
  const u = await open(mm, m).units(["S.Len"]);
  assert.equal(u.fields["S.Len"], null);
  assert.deepEqual(u.models.map((x) => [x.model, x.fields["S.Len"]]), [[0, "mm"], [1, "m"]]);
  for (const x of [mm, m, same]) x.close();
});

test("several models: a model's tiles moved to the first one's origin, renamed, ids offset", async () => {
  const { federateChunk, federateMeta, ID_SPACE, localId, modelIndex, globalId } = await import("./viewer/core/models.js");
  const { chunkMeta } = await import("./ifcnext-worker.js");
  const m = ifc.open(readFileSync(new URL("../../examples/web-viewer/samples/apartment.ifc", here)));
  m.streamBegin({ instancing: 1 });
  const shift = [10, 0, -5];
  let chunks = 0, instances = 0, quantised = 0, plain = 0;
  for (let raw; (raw = m.streamNext(1)); ) {
    const c = decodeChunk(raw), meta = chunkMeta(raw.slice().buffer);
    const before = { ids: [...c.products.ids], matrices: [...c.instances.matrices], centers: c.batches.map((b) => b.quant?.center.slice()) };
    assert.equal(federateChunk(c, 0, shift), c, "the first model's tiles stay as they are");
    const f = federateChunk(c, 2, shift);
    chunks++;
    // ids: in the third model's space, and back
    [...f.products.ids].forEach((id, r) => {
      assert.equal(id, 2 * ID_SPACE + c.products.ids[r]);
      assert.equal(modelIndex(id), 2);
      assert.equal(localId(id), c.products.ids[r]);
      assert.equal(globalId(2, localId(id)), id);
    });
    // shared geometries renamed, everywhere they are named
    for (const g of f.geometries) assert.match(String(g.key), /^2:/);
    for (let k = 0; k < f.instances.count; k++) {
      assert.equal(f.instances.keys[k], `2:${c.instances.keys[k]}`);
      for (let a = 0; a < 3; a++) assert.ok(Math.abs(f.instances.matrices[k * 16 + 12 + a] - (c.instances.matrices[k * 16 + 12 + a] + shift[a])) < 1e-3);
      instances++;
    }
    // positions moved: the centre of a quantised batch, else each vertex
    f.batches.forEach((b, i) => {
      const o = c.batches[i];
      if (o.quant) {
        quantised++;
        assert.deepEqual(b.quant.center, o.quant.center.map((v, a) => v + shift[a]));
        assert.equal(b.positions, o.positions, "quantised positions are not copied");
      } else if (o.positions.length) {
        plain++;
        for (let k = 0; k < Math.min(o.positions.length, 30); k++) assert.ok(Math.abs(b.positions[k] - (o.positions[k] + shift[k % 3])) < 1e-4);
      }
    });
    if (c.bounds) assert.deepEqual(f.bounds, c.bounds.map((p) => p.map((v, a) => v + shift[a])));
    // the tile's metadata, as the manifest lists it
    const fm = federateMeta(meta, 2, shift);
    assert.deepEqual(fm.bounds, meta.bounds.map((p) => p.map((v, a) => v + shift[a])));
    for (const k of [...(fm.defines ?? []), ...(fm.uses ?? [])]) assert.match(String(k), /^2:/);
    assert.equal(federateMeta(meta, 0, shift), meta);
    // the chunk itself is left as it was (it may be drawn as the first model elsewhere)
    assert.deepEqual([...c.products.ids], before.ids);
    assert.deepEqual([...c.instances.matrices], before.matrices);
    assert.deepEqual(c.batches.map((b) => b.quant?.center), before.centers);
  }
  assert.ok(chunks > 0 && quantised + plain > 0, `${chunks} chunks`);
  m.close();
});

test("several models: viewer.data merges the queries of every model", async () => {
  const { ModelData, globalId, ID_SPACE } = await import("./viewer/core/models.js");
  const a = ifc.open(readFileSync(new URL("../../examples/web-viewer/samples/apartment.ifc", here)));
  const c = ifc.open(bytes("wall_opening.ifc"));
  // the parts of a Viewer that ModelData uses; the engines answer as the worker does
  const viewer = { engine: a, models: [{ index: 0, name: "a.ifc", engine: a, ready: true }, { index: 1, name: "c.ifc", engine: c, ready: true }] };
  const data = new ModelData(viewer);
  const wallsA = a.elements({ types: ["IfcWall"], select: ["id", "name"] }), wallsC = c.elements({ types: ["IfcWall"], select: ["id", "name"] });
  const walls = await data.elements({ types: ["IfcWall"], select: ["id", "name", "model"] });
  assert.deepEqual(walls, [...wallsA.map((r) => ({ ...r, model: "a.ifc" })), ...wallsC.map((r) => ({ ...r, id: globalId(1, r.id), model: "c.ifc" }))]);
  assert.equal((await data.elements({ types: ["IfcWall"], limit: 2 })).length, 2);
  // counts add up, by their keys
  const g = await data.group({ by: ["type"], types: ["IfcWall", "IfcSlab"] });
  const count = (m, t) => m.group({ by: ["type"], types: [t] }).rows[0]?.count ?? 0;
  assert.deepEqual(g.rows.map((r) => [r.keys[0], r.count]), [["IFCSLAB", count(a, "IfcSlab") + count(c, "IfcSlab")], ["IFCWALL", count(a, "IfcWall") + count(c, "IfcWall")]]);
  assert.equal((await data.group({ by: [] })).rows[0].count, a.group({ by: [] }).rows[0].count + c.group({ by: [] }).rows[0].count);
  // a root per model, its ids the viewer's
  const tree = await data.tree();
  assert.deepEqual(tree.map((r) => [r.id, r.model, r.name]), [[null, 0, "a.ifc"], [null, 1, "c.ifc"]]);
  assert.equal(tree[1].children[0].id, globalId(1, c.tree()[0].id));
  // properties from the model the id belongs to, with its own id
  const p = await data.properties(walls.at(-1).id);
  assert.equal(p.model, "c.ifc");
  assert.equal(p.entity.id, wallsC[0].id);
  assert.equal(p.entity.id, walls.at(-1).id % ID_SPACE);
  await assert.rejects(data.properties(globalId(7, 1)), /no model holds/);
  // info sums the entity counts; units: a unit only where every model agrees
  const info = await data.info();
  assert.equal(info.entities, a.info().entities + c.info().entities);
  assert.deepEqual(info.models.map((i) => i.name), ["a.ifc", "c.ifc"]);
  const f = "Qto_WallBaseQuantities.Length", ua = a.units([f]).fields[f], uc = c.units([f]).fields[f];
  const u = await data.units([f]);
  assert.equal(u.fields[f], ua == null || uc == null || ua === uc ? ua ?? uc ?? null : null);
  assert.equal(u.models.length, 2);
  // one model: its engine as it is (plus the viewer's "model" field when asked for)
  viewer.models = viewer.models.slice(0, 1);
  assert.deepEqual(await data.elements({ types: ["IfcWall"], select: ["id", "name"] }), wallsA);
  assert.deepEqual((await data.elements({ types: ["IfcWall"], select: ["id", "model"] })).map((r) => r.model), wallsA.map(() => "a.ifc"));
  assert.deepEqual(await data.tree(), a.tree());
  a.close();
  c.close();
});

test("viewer languages cover every label and preserve interpolation fields", async () => {
  const { Viewer } = await import("./ifcnext-viewer.js");
  const { en } = Viewer.strings;
  const fields = (s) => (s.match(/\{\w+\}/g) ?? []).sort();
  for (const locale of ["vi", "ja", "zh"]) {
    const strings = Viewer.strings[locale];
    assert.deepEqual(Object.keys(strings).sort(), Object.keys(en).sort(), locale);
    for (const [key, value] of Object.entries(strings)) {
      assert.ok(value.trim(), key);
      assert.deepEqual(fields(value), fields(en[key]), locale + " " + key);
    }
    const v = Object.assign(Object.create(Viewer.prototype), { options: {}, locale });
    assert.notEqual(v.t("toolbar.properties"), en["toolbar.properties"]);
    assert.match(v.t("loading.title", { name: "sample.ifc" }), /sample\.ifc/);
    assert.equal(v.errorText(new Error("no model is open")), strings["error.model"]);
    assert.equal(v.errorText({ code: "too_large" }), strings["error.size"]);
    assert.equal(v.errorText({ code: "changed" }), strings["error.changed"]);
    assert.equal(v.errorText({ code: "ifc" }), strings["error.file"]);
    assert.match(v.errorText(new Error("cannot download sample.ifc: HTTP 404")), /HTTP 404/);
  }
});
