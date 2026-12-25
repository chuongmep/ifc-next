// ifcnext (Node SDK) vs IFClite (@ifc-lite/sdk headless + @ifc-lite/geometry + @ifc-lite/create):
// the same tasks as compare.py, in Node.js, each run in a fresh process.
//
//   cd bench/compare && npm install --ignore-scripts
//   node node_compare.mjs --plans plans.json --out results-node.json [--repeat 3] [--walls 20000]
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

const LIBS = { ifcnext, ifclite: lite };

// ------------------------------------------------------------------ worker / driver

function privateMb() {
  const m = process.memoryUsage();
  return m.rss / 2 ** 20;
}

async function worker(lib, task, path, params) {
  if (lib === 'ifcnext') nx(); // library load is not timed
  else { await import('@ifc-lite/sdk/headless'); await import('@ifc-lite/geometry'); await import('@ifc-lite/create'); }
  let peak = privateMb();
  const base = peak;
  const timer = setInterval(() => { peak = Math.max(peak, privateMb()); }, 5);
  const t = performance.now();
  const result = await LIBS[lib][task](path, params);
  const seconds = (performance.now() - t) / 1000;
  clearInterval(timer);
  peak = Math.max(peak, privateMb());
  process.stdout.write(JSON.stringify({ seconds, mem_mb: peak - base, result }) + '\n');
}

function run(lib, task, path, params, env = {}) {
  const r = spawnSync(process.execPath, ['--max-old-space-size=16384', fileURLToPath(import.meta.url), '--worker', lib, task, path || '-', JSON.stringify(params)],
    { encoding: 'utf8', env: { ...process.env, ...env }, cwd: here, maxBuffer: 1 << 26 });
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
  const pkg = (n) => JSON.parse(readFileSync(join(here, 'node_modules', n, 'package.json'), 'utf8')).version;
  const out = {
    versions: { node: process.version, ifcnext: nx().version().version, '@ifc-lite/sdk': pkg('@ifc-lite/sdk'), '@ifc-lite/geometry': pkg('@ifc-lite/geometry'), '@ifc-lite/create': pkg('@ifc-lite/create') },
    repeat, runs: [],
  };
  const measure = (task, model, path, params, variants) => {
    const row = { task, model, results: {} };
    for (const [name, lib, env] of variants) {
      const rs = Array.from({ length: repeat }, () => run(lib, task, path, params, env));
      row.results[name] = { seconds: median(rs.map((r) => r.seconds)), all: rs.map((r) => r.seconds), mem_mb: median(rs.map((r) => r.mem_mb)), result: rs[rs.length - 1].result };
      console.log(`  ${task.padEnd(9)} ${model.padEnd(32)} ${name.padEnd(20)} ${row.results[name].seconds.toFixed(3).padStart(8)} s ${row.results[name].mem_mb.toFixed(0).padStart(7)} MB  ${JSON.stringify(row.results[name].result).slice(0, 90)}`);
    }
    row.agree = same(task, row.results.ifcnext.result, row.results.ifclite.result);
    if (!row.agree) console.log(`  !! results differ for ${task} on ${model}`);
    out.runs.push(row);
  };
  for (const [path, p] of Object.entries(plans)) {
    const model = basename(path);
    console.log(`${model}: ${(statSync(path).size / 2 ** 20).toFixed(1)} MB`);
    for (const task of tasks.filter((t) => t !== 'write')) {
      measure(task, model, path, { ...p, threads: 0 }, [['ifclite', 'ifclite'], ['ifcnext', 'ifcnext']]);
    }
  }
  if (tasks.includes('write')) {
    const d = mkdtempSync(join(tmpdir(), 'nxw'));
    const row = { task: 'write', model: `${walls} walls`, results: {} };
    for (const lib of ['ifclite', 'ifcnext']) {
      const rs = Array.from({ length: repeat }, () => run(lib, 'write', null, { walls, out: join(d, `${lib}.ifc`) }));
      row.results[lib] = { seconds: median(rs.map((r) => r.seconds)), all: rs.map((r) => r.seconds), mem_mb: median(rs.map((r) => r.mem_mb)), result: rs[0].result,
        file_mb: statSync(join(d, `${lib}.ifc`)).size / 2 ** 20 };
      console.log(`  write     ${walls} walls ${lib.padEnd(20)} ${row.results[lib].seconds.toFixed(3).padStart(8)} s ${row.results[lib].mem_mb.toFixed(0).padStart(7)} MB`);
    }
    // cross-read: ifcnext counts the walls in both files
    const m1 = nx().open(join(d, 'ifclite.ifc')), m2 = nx().open(join(d, 'ifcnext.ifc'));
    row.cross = { 'ifclite file: IfcWall': m1.count({ types: ['IfcWall'] }), 'ifcnext file: IfcWall': m2.count({ types: ['IfcWall'] }) };
    m1.close(); m2.close();
    const { openModel } = await import('@ifc-lite/sdk/headless');
    const lm = await openModel(readFileSync(join(d, 'ifcnext.ifc')));
    row.cross['IFClite reads ifcnext file: IfcWall'] = lm.bim.query().byType('IfcWall').count();
    lm.close();
    row.agree = Object.values(row.cross).every((v) => v === walls);
    console.log('  cross-read:', JSON.stringify(row.cross));
    out.runs.push(row);
  }
  writeFileSync(arg('--out', join(here, 'results-node.json')), JSON.stringify(out, null, 1));
  console.log('wrote results');
}

await main();
