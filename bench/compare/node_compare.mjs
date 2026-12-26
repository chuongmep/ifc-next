// ifcnext (Node SDK) vs IFClite (@ifc-lite/sdk headless + @ifc-lite/geometry + @ifc-lite/create)
// vs web-ifc (WASM): the same tasks as compare.py, in Node.js, each run in a fresh process.
//
//   cd bench/compare && npm install --ignore-scripts
//   node node_compare.mjs --plans plans.json --out results-node.json [--repeat 3] [--walls 20000]
//        [--libs ifclite,webifc]   the libraries to compare ifcnext with
//
// plans.json comes from `python compare.py --plans-only` (classes, storey and property per model),
// so both comparisons ask exactly the same questions.
import { spawnSync } from 'node:child_process';
import { readFileSync, writeFileSync, statSync, mkdtempSync } from 'node:fs';
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { join, dirname, basename } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const require = createRequire(import.meta.url);

// ------------------------------------------------------------------ tasks: ifcnext

const nx = () => require('../../bindings/node/ifcnext.js');

const ifcnext = {
  async open(path) {
    const m = nx().open(path);
    try { return { schema: m.info().schema }; } finally { m.close(); }
  },
  async count(path, p) {
    const m = nx().open(path);
    try { return Object.fromEntries(p.classes.map((c) => [c, m.count({ types: [c] })])); } finally { m.close(); }
  },
  async props(path, p) {
    const m = nx().open(path);
    let elements = 0, properties = 0;
    try {
      for (const r of m.elements({ types: p.element_classes, select: ['props'] })) {
        elements++;
        for (const ps of Object.values(r.props || {})) properties += Object.keys(ps).length;
      }
    } finally { m.close(); }
    return { elements, properties };
  },
  async query(path, p) {
    const m = nx().open(path);
    try {
      const where = [...(p.storey ? [`container=${p.storey}`] : []), ...(p.prop ? [`${p.prop}?`] : [])];
      const rows = [...m.elements({ types: [p.class], where, select: ['guid', 'name', ...(p.prop ? [p.prop] : [])] })];
      return { rows: rows.length, guids: rows.map((r) => r.guid).sort().slice(0, 5) };
    } finally { m.close(); }
  },
  async geometry(path, p) {
    // the CLI convert (geometry + writing a GLB); the SDKs have no mesh op yet
    const d = mkdtempSync(join(tmpdir(), 'nxg'));
    const args = [...(p.threads ? ['-j', String(p.threads)] : []), '-f', 'json', 'convert', path, join(d, 'out.glb')];
    const r = spawnSync(process.env.IFCNEXT_CLI || 'ifcnext', args, { encoding: 'utf8' });
    if (r.status !== 0) throw new Error(r.stderr);
    const out = JSON.parse(r.stdout);
    const s = out.geometry ?? out; // the CLI puts the counts under "geometry" since the convert tables
    return { products: s.products, triangles: s.triangles };
  },
  async write(_path, p) {
    const lib = nx();
    const w = new lib.Handle(JSON.stringify({ op: 'writer.new', path: p.out, schema: 'IFC4', units: 'm', project: 'Bench' }));
    w.call('storey', { name: 'L1', elevation: 0 });
    for (let i = 0; i < p.walls; i++) {
      w.call('element', {
        class: 'IfcWall', name: `W${i}`, storey: 'L1', predefined_type: 'SOLIDWALL',
        placement: { origin: [(i % 100) * 5, Math.floor(i / 100) * 5, 0] },
        extrusions: [{ profile: { type: 'rectangle', x: 4, y: 0.2 }, depth: 3 }],
        psets: { Pset_WallCommon: { IsExternal: i % 2 === 0, FireRating: 'REI60' } },
      });
    }
    w.call('finish');
    w.close();
    return { walls: p.walls };
  },
};

// ------------------------------------------------------------------ tasks: IFClite

const lite = {
  async _open(path) {
    const { openModel } = await import('@ifc-lite/sdk/headless');
    const m = await openModel(await readFile(path));
    if (m.report.completeness !== 'complete') throw new Error(`IFClite: ${m.report.completeness} coverage`);
    return m;
  },
  async open(path) {
    const m = await lite._open(path);
    try { return { schema: String(m.store.schemaVersion) }; } finally { m.close(); }
  },
  async count(path, p) {
    const m = await lite._open(path);
    try {
      // byType includes subtypes; count exact classes like the other libraries
      return Object.fromEntries(p.classes.map((c) => [c, m.bim.query().byType(c).toArray().filter((e) => e.type.toUpperCase() === c.toUpperCase()).length]));
    } finally { m.close(); }
  },
  async props(path, p) {
    const m = await lite._open(path);
    let elements = 0, properties = 0;
    try {
      const want = new Set(p.element_classes.map((c) => c.toUpperCase()));
      for (const e of m.bim.query().byType(...p.element_classes).toArray()) {
        if (!want.has(e.type.toUpperCase())) continue;
        elements++;
        // occurrence psets + quantity sets + type psets, merged by name like the others
        const sets = new Map();
        const add = (name, names) => { const s = sets.get(name) || new Set(); names.forEach((n) => s.add(n)); sets.set(name, s); };
        for (const t of m.bim.typeProperties(e.ref)?.properties ?? []) add(t.name, t.properties.map((x) => x.name));
        for (const ps of m.bim.properties(e.ref)) add(ps.name, ps.properties.map((x) => x.name));
        for (const qs of m.bim.quantities(e.ref)) add(qs.name, qs.quantities.map((x) => x.name));
        for (const s of sets.values()) properties += s.size;
      }
    } finally { m.close(); }
    return { elements, properties };
  },
  async query(path, p) {
    const m = await lite._open(path);
    const [pset, prop] = p.prop ? [p.prop.slice(0, p.prop.indexOf('.')), p.prop.slice(p.prop.indexOf('.') + 1)] : [null, null];
    try {
      const rows = [];
      for (const e of m.bim.query().byType(p.class).toArray()) {
        if (e.type.toUpperCase() !== p.class.toUpperCase()) continue;
        if (p.storey && (m.bim.containedIn(e.ref) ?? m.bim.storey(e.ref))?.name !== p.storey) continue;
        if (!pset) { rows.push(e.globalId); continue; }
        let v = m.bim.property(e.ref, pset, prop);
        if (v === null) {
          const t = m.bim.typeProperties(e.ref)?.properties.find((s) => s.name === pset);
          v = t?.properties.find((x) => x.name === prop)?.value ?? null;
        }
        if (v === null) v = m.bim.quantity(e.ref, pset, prop);
        if (v === null || v === undefined) continue;
        rows.push(e.globalId);
      }
      return { rows: rows.length, guids: rows.sort().slice(0, 5) };
    } finally { m.close(); }
  },
  async geometry(path) {
    const { GeometryProcessor } = await import('@ifc-lite/geometry');
    const g = new GeometryProcessor();
    await g.init();
    const r = await g.process(new Uint8Array(await readFile(path)));
    // IFClite also returns opening (and space) meshes; count products like the others
    const skip = new Set(['IFCOPENINGELEMENT', 'IFCSPACE']);
    const kept = r.meshes.filter((x) => !skip.has(String(x.ifcType).toUpperCase()));
    return { products: new Set(kept.map((x) => x.expressId)).size, triangles: kept.reduce((n, x) => n + x.indices.length / 3, 0),
             opening_meshes: r.meshes.length - kept.length };
  },
  async write(_path, p) {
    const { IfcCreator } = await import('@ifc-lite/create');
    const c = new IfcCreator({ Name: 'Bench', Schema: 'IFC4' });
    const st = c.addIfcBuildingStorey({ Name: 'L1', Elevation: 0 });
    for (let i = 0; i < p.walls; i++) {
      const x = (i % 100) * 5, y = Math.floor(i / 100) * 5;
      const w = c.addIfcWall(st, { Name: `W${i}`, Start: [x - 2, y, 0], End: [x + 2, y, 0], Thickness: 0.2, Height: 3, PredefinedType: 'SOLIDWALL' });
      c.addIfcPropertySet(w, { Name: 'Pset_WallCommon', Properties: [{ Name: 'IsExternal', NominalValue: i % 2 === 0 }, { Name: 'FireRating', NominalValue: 'REI60' }] });
    }
    writeFileSync(p.out, c.toIfc().content);
    return { walls: p.walls };
  },
};

// ------------------------------------------------------------------ tasks: web-ifc

let W, api; // set by `load`: compiling the module is not timed

const ROOT = new Set(['expressID', 'type', 'GlobalId', 'OwnerHistory', 'Name', 'Description']);
const PREDEFINED = /Properties$/;

const webifc = {
  async load() {
    W = require('web-ifc');
    api = new W.IfcAPI();
    await api.Init();
    api.SetLogLevel(W.LogLevel.LOG_LEVEL_OFF);
  },
  _open(path) {
    const m = api.OpenModel(readFileSync(path));
    if (m < 0) throw new Error('web-ifc cannot open the file');
    return m;
  },
  _ids(m, cls) {
    const v = api.GetLineIDsWithType(m, W[cls.toUpperCase()]);
    return Array.from({ length: v.size() }, (_, i) => v.get(i));
  },
  // The sets of every element, from one walk over the relations: `api.properties.getPropertySets`
  // walks all of them again for each element.
  _sets(m) {
    const known = new Map(), own = new Map(), typed = new Map();
    const read = (id) => {
      if (known.has(id)) return known.get(id);
      const line = api.GetLine(m, id);
      const members = line.HasProperties ?? line.Quantities;
      const set = members || PREDEFINED.test(line.constructor.name) ? { name: line.Name?.value, values: new Map() } : null;
      for (const h of members ?? []) {
        const q = api.GetLine(m, h.value);
        set.values.set(q.Name.value, q.NominalValue === undefined ? true : q.NominalValue);
      }
      if (set && !members) { // a predefined set (IfcDoorPanelProperties, ...): its attributes are the properties
        for (const [k, v] of Object.entries(line)) if (!ROOT.has(k) && v !== null && v !== undefined) set.values.set(k, v);
      }
      known.set(id, set);
      return set;
    };
    const add = (map, id, sets) => map.set(id, [...(map.get(id) ?? []), ...sets]);
    for (const id of webifc._ids(m, 'IfcRelDefinesByType')) {
      const rel = api.GetLine(m, id);
      const sets = (api.GetLine(m, rel.RelatingType.value).HasPropertySets ?? []).map((h) => read(h.value)).filter(Boolean);
      for (const o of rel.RelatedObjects) add(typed, o.value, sets);
    }
    for (const id of webifc._ids(m, 'IfcRelDefinesByProperties')) {
      const rel = api.GetLine(m, id);
      const sets = [rel.RelatingPropertyDefinition].flat().map((h) => read(h.value)).filter(Boolean);
      for (const o of rel.RelatedObjects) add(own, o.value, sets);
    }
    return (id) => {
      const merged = new Map();
      for (const { name, values } of [...(typed.get(id) ?? []), ...(own.get(id) ?? [])]) {
        merged.set(name, new Map([...(merged.get(name) ?? []), ...values]));
      }
      return merged;
    };
  },
  async open(path) {
    return { schema: api.GetModelSchema(webifc._open(path)) };
  },
  async count(path, p) {
    const m = webifc._open(path);
    return Object.fromEntries(p.classes.map((c) => [c, api.GetLineIDsWithType(m, W[c.toUpperCase()]).size()]));
  },
  async props(path, p) {
    const m = webifc._open(path), sets = webifc._sets(m);
    let elements = 0, properties = 0;
    for (const c of p.element_classes) {
      for (const id of webifc._ids(m, c)) {
        elements++;
        for (const values of sets(id).values()) properties += values.size;
      }
    }
    return { elements, properties };
  },
  async query(path, p) {
    const m = webifc._open(path), sets = p.prop ? webifc._sets(m) : null;
    const [pset, prop] = p.prop ? [p.prop.slice(0, p.prop.indexOf('.')), p.prop.slice(p.prop.indexOf('.') + 1)] : [null, null];
    const inside = new Set();
    if (p.storey) {
      for (const id of webifc._ids(m, 'IfcRelContainedInSpatialStructure')) {
        const rel = api.GetLine(m, id);
        if (api.GetLine(m, rel.RelatingStructure.value).Name?.value !== p.storey) continue;
        for (const e of rel.RelatedElements) inside.add(e.value);
      }
      // the parts of an element are where the element is
      const parts = new Map();
      for (const id of webifc._ids(m, 'IfcRelAggregates')) {
        const rel = api.GetLine(m, id), whole = rel.RelatingObject.value;
        parts.set(whole, [...(parts.get(whole) ?? []), ...rel.RelatedObjects.map((o) => o.value)]);
      }
      for (const id of inside) for (const part of parts.get(id) ?? []) inside.add(part); // a Set also visits what is added
    }
    const guids = [];
    for (const id of webifc._ids(m, p.class)) {
      if (p.storey && !inside.has(id)) continue;
      if (pset && (sets(id).get(pset)?.get(prop) ?? null) === null) continue;
      guids.push(api.GetLine(m, id).GlobalId.value);
    }
    return { rows: guids.length, guids: guids.sort().slice(0, 5) };
  },
  async geometry(path) {
    const m = webifc._open(path), shapes = new Map(), products = new Set();
    let triangles = 0;
    // leaves out openings and spaces by itself
    api.StreamAllMeshes(m, (mesh) => {
      let n = 0;
      for (let i = 0; i < mesh.geometries.size(); i++) {
        const id = mesh.geometries.get(i).geometryExpressID;
        if (!shapes.has(id)) { // a shape used many times is copied out once
          const g = api.GetGeometry(m, id);
          shapes.set(id, { vertices: api.GetVertexArray(g.GetVertexData(), g.GetVertexDataSize()), indices: api.GetIndexArray(g.GetIndexData(), g.GetIndexDataSize()) });
          g.delete();
        }
        n += shapes.get(id).indices.length / 3;
      }
      if (n) products.add(mesh.expressID);
      triangles += n;
    });
    return { products: products.size, triangles };
  },
  async write(_path, p) {
    const m = api.CreateModel({ schema: 'IFC4', name: 'bench', description: [], authors: [], organizations: [], authorization: '' });
    const S = W.IFC4;
    let id = 1;
    const add = (line) => { line.expressID = id++; api.WriteLine(m, line); return new W.Handle(line.expressID); };
    const guid = () => api.CreateIFCGloballyUniqueId(m);
    const label = (v) => new S.IfcLabel(v), len = (v) => new S.IfcLengthMeasure(v), plen = (v) => new S.IfcPositiveLengthMeasure(v), real = (v) => new S.IfcReal(v);
    const point = (...v) => add(new S.IfcCartesianPoint(v.map(len)));
    const dir = (...v) => add(new S.IfcDirection(v.map(real)));
    const z = dir(0, 0, 1), world = add(new S.IfcAxis2Placement3D(point(0, 0, 0), z, dir(1, 0, 0)));
    const context = add(new S.IfcGeometricRepresentationContext(null, label('Model'), new S.IfcDimensionCount(3), real(1e-5), world, null));
    const body = add(new S.IfcGeometricRepresentationSubContext(label('Body'), label('Model'), context, null, S.IfcGeometricProjectionEnum.MODEL_VIEW, null));
    const units = add(new S.IfcUnitAssignment([add(new S.IfcSIUnit(S.IfcUnitEnum.LENGTHUNIT, null, S.IfcSIUnitName.METRE))]));
    const project = add(new S.IfcProject(guid(), null, label('Bench'), null, null, null, null, [context], units));
    const placement = add(new S.IfcLocalPlacement(null, world));
    const storey = add(new S.IfcBuildingStorey(guid(), null, label('L1'), null, null, placement, null, null, S.IfcElementCompositionEnum.ELEMENT, len(0)));
    add(new S.IfcRelAggregates(guid(), null, null, null, project, [storey]));
    const walls = [];
    for (let i = 0; i < p.walls; i++) {
      const profile = add(new S.IfcRectangleProfileDef(S.IfcProfileTypeEnum.AREA, null, add(new S.IfcAxis2Placement2D(point(0, 0), null)), plen(4), plen(0.2)));
      const solid = add(new S.IfcExtrudedAreaSolid(profile, null, z, plen(3)));
      const shape = add(new S.IfcProductDefinitionShape(null, null, [add(new S.IfcShapeRepresentation(body, label('Body'), label('SweptSolid'), [solid]))]));
      const at = add(new S.IfcLocalPlacement(placement, add(new S.IfcAxis2Placement3D(point((i % 100) * 5, Math.floor(i / 100) * 5, 0), null, null))));
      const wall = add(new S.IfcWall(guid(), null, label(`W${i}`), null, null, at, shape, null, S.IfcWallTypeEnum.SOLIDWALL));
      const set = add(new S.IfcPropertySet(guid(), null, label('Pset_WallCommon'), null, [
        add(new S.IfcPropertySingleValue(new S.IfcIdentifier('IsExternal'), null, new S.IfcBoolean(i % 2 === 0), null)),
        add(new S.IfcPropertySingleValue(new S.IfcIdentifier('FireRating'), null, label('REI60'), null))]));
      add(new S.IfcRelDefinesByProperties(guid(), null, null, null, [wall], set));
      walls.push(wall);
    }
    add(new S.IfcRelContainedInSpatialStructure(guid(), null, null, null, walls, storey));
    writeFileSync(p.out, api.SaveModel(m));
    return { walls: p.walls };
  },
};

const LIBS = { ifcnext, ifclite: lite, webifc };
const PACKAGES = { ifclite: ['@ifc-lite/sdk', '@ifc-lite/geometry', '@ifc-lite/create'], webifc: ['web-ifc'] };

// ------------------------------------------------------------------ worker / driver

/** The highest memory of this process: Linux knows it; elsewhere a timer looks, which synchronous code holds up. */
function peakMb() {
  if (process.platform !== 'linux') return privateMb();
  return Number(/VmHWM:\s+(\d+)/.exec(readFileSync('/proc/self/status', 'utf8'))[1]) / 1024;
}

function privateMb() {
  const m = process.memoryUsage();
  return m.rss / 2 ** 20;
}

async function worker(lib, task, path, params) {
  if (lib === 'ifcnext') nx(); // library load is not timed
  else if (lib === 'webifc') await webifc.load();
  else { await import('@ifc-lite/sdk/headless'); await import('@ifc-lite/geometry'); await import('@ifc-lite/create'); }
  let peak = privateMb();
  const base = peak;
  const timer = setInterval(() => { peak = Math.max(peak, privateMb()); }, 5);
  const t = performance.now();
  const result = await LIBS[lib][task](path, params);
  const seconds = (performance.now() - t) / 1000;
  clearInterval(timer);
  peak = Math.max(peak, peakMb());
  process.stdout.write(JSON.stringify({ seconds, mem_mb: peak - base, result }) + '\n', () => process.exit(0)); // some libraries leave workers behind
}

function run(lib, task, path, params, env = {}) {
  // ifcnext must not profit from an index saved by an earlier run
  const r = spawnSync(process.execPath, ['--max-old-space-size=16384', fileURLToPath(import.meta.url), '--worker', lib, task, path || '-', JSON.stringify(params)],
    { encoding: 'utf8', env: { ...process.env, IFCNEXT_INDEX: 'off', ...env }, cwd: here, maxBuffer: 1 << 26 });
  if (r.status !== 0) throw new Error(`${lib} ${task} ${path}: ${r.stderr.slice(-3000)}`);
  const lines = r.stdout.trim().split('\n');
  return JSON.parse(lines[lines.length - 1]);
}

const median = (a) => { const s = [...a].sort((x, y) => x - y); return s[Math.floor(s.length / 2)]; };

function same(task, a, b) {
  if (task === 'geometry' || task === 'open') return true; // compared by hand in the report (see notes)
  return JSON.stringify(a) === JSON.stringify(b);
}

async function main() {
  const argv = process.argv.slice(2);
  if (argv[0] === '--worker') {
    const [, lib, task, path, params] = argv;
    return worker(lib, task, path === '-' ? null : path, JSON.parse(params));
  }
  const arg = (k, d) => { const i = argv.indexOf(k); return i >= 0 ? argv[i + 1] : d; };
  const plans = JSON.parse(readFileSync(arg('--plans', join(here, 'plans.json')), 'utf8'));
  const repeat = Number(arg('--repeat', 3));
  const walls = Number(arg('--walls', 20000));
  const tasks = arg('--tasks', 'open,count,props,query,geometry,write').split(',');
  const others = arg('--libs', 'ifclite,webifc').split(',');
  const pkg = (n) => JSON.parse(readFileSync(join(here, 'node_modules', n, 'package.json'), 'utf8')).version;
  const out = {
    versions: { node: process.version, ifcnext: nx().version().version, ...Object.fromEntries(others.flatMap((l) => PACKAGES[l]).map((n) => [n, pkg(n)])) },
    repeat, runs: [],
  };
  const measure = (task, model, path, params, variants) => {
    const row = { task, model, results: {} };
    for (const [name, lib, env] of variants) {
      const rs = Array.from({ length: repeat }, () => run(lib, task, path, params, env));
      row.results[name] = { seconds: median(rs.map((r) => r.seconds)), all: rs.map((r) => r.seconds), mem_mb: median(rs.map((r) => r.mem_mb)), result: rs[rs.length - 1].result };
      console.log(`  ${task.padEnd(9)} ${model.padEnd(32)} ${name.padEnd(20)} ${row.results[name].seconds.toFixed(3).padStart(8)} s ${row.results[name].mem_mb.toFixed(0).padStart(7)} MB  ${JSON.stringify(row.results[name].result).slice(0, 90)}`);
    }
    row.agree = others.every((l) => same(task, row.results.ifcnext.result, row.results[l].result));
    if (!row.agree) console.log(`  !! results differ for ${task} on ${model}`);
    out.runs.push(row);
  };
  for (const [path, p] of Object.entries(plans)) {
    const model = basename(path);
    console.log(`${model}: ${(statSync(path).size / 2 ** 20).toFixed(1)} MB`);
    for (const task of tasks.filter((t) => t !== 'write')) {
      measure(task, model, path, { ...p, threads: 0 }, [...others, 'ifcnext'].map((l) => [l, l]));
    }
  }
  if (tasks.includes('write')) {
    const d = mkdtempSync(join(tmpdir(), 'nxw'));
    const row = { task: 'write', model: `${walls} walls`, results: {} };
    for (const lib of [...others, 'ifcnext']) {
      const rs = Array.from({ length: repeat }, () => run(lib, 'write', null, { walls, out: join(d, `${lib}.ifc`) }));
      row.results[lib] = { seconds: median(rs.map((r) => r.seconds)), all: rs.map((r) => r.seconds), mem_mb: median(rs.map((r) => r.mem_mb)), result: rs[0].result,
        file_mb: statSync(join(d, `${lib}.ifc`)).size / 2 ** 20 };
      console.log(`  write     ${walls} walls ${lib.padEnd(20)} ${row.results[lib].seconds.toFixed(3).padStart(8)} s ${row.results[lib].mem_mb.toFixed(0).padStart(7)} MB`);
    }
    // cross-read: ifcnext counts the walls in every file, the others in that of ifcnext
    row.cross = {};
    for (const lib of [...others, 'ifcnext']) {
      const m = nx().open(join(d, `${lib}.ifc`));
      row.cross[`${lib} file: IfcWall`] = m.count({ types: ['IfcWall'] });
      m.close();
    }
    for (const lib of others) {
      if (LIBS[lib].load) await LIBS[lib].load();
      row.cross[`${lib} reads ifcnext file: IfcWall`] = (await LIBS[lib].count(join(d, 'ifcnext.ifc'), { classes: ['IfcWall'] })).IfcWall;
    }
    row.agree = Object.values(row.cross).every((v) => v === walls);
    console.log('  cross-read:', JSON.stringify(row.cross));
    out.runs.push(row);
  }
  writeFileSync(arg('--out', join(here, 'results-node.json')), JSON.stringify(out, null, 1));
  console.log('wrote results');
}

await main();
