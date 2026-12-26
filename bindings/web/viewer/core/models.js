// Several models in one view. The first model opened (`viewer.load`) sets the
// origin; every model added after it (`viewer.add`) goes into the same tile
// scene, moved to that origin, so drawing, picking, hiding and selecting work
// across models as they do in one.
//
// Each model keeps its own engine (its workers and its copy of the IFC). In
// the scene its tiles come after those of the models before it, its shared
// geometries are named `"<model>:<key>"`, and its STEP ids become
// `model * ID_SPACE + id`: the first model's ids stay as they are.

/** STEP ids of model `m` (0 = the first) are `m * ID_SPACE + id` in the viewer. */
export const ID_SPACE = 2 ** 32;

/** The index of the model an id (or a handle) of the viewer belongs to. */
export const modelIndex = (p) => Math.floor((typeof p === "number" ? p : p?.id ?? 0) / ID_SPACE);

/** The STEP id in its own file of an id (or a handle) of the viewer. */
export const localId = (p) => (typeof p === "number" ? p : p?.id ?? 0) % ID_SPACE;

/** The viewer's id of STEP id `id` of model `m`. */
export const globalId = (m, id) => m * ID_SPACE + id;

const key = (m, k) => (m ? `${m}:${k}` : k);

/**
 * Tile metadata of model `m`, moved by `shift` ([x, y, z], scene axes): its
 * bounds and the names of the shared geometries it defines and uses.
 */
export function federateMeta(meta, m, shift) {
  if (!meta || !m) return meta;
  const out = { ...meta };
  if (meta.bounds) out.bounds = meta.bounds.map((p) => p.map((v, i) => v + shift[i]));
  if (meta.defines) out.defines = meta.defines.map((k) => key(m, k));
  if (meta.uses) out.uses = meta.uses.map((k) => key(m, k));
  return out;
}

/**
 * A decoded tile of model `m`, moved by `shift` and renamed: positions (the
 * centre of quantised batches, else each vertex), instance matrices, bounds,
 * geometry names and STEP ids. Shared geometries are in their own axes: only
 * where they are placed moves.
 */
export function federateChunk(chunk, m, shift) {
  if (!m) return chunk;
  const [sx, sy, sz] = shift, moved = sx || sy || sz;
  const batches = chunk.batches.map((b) => {
    if (!moved) return b;
    if (b.quant) return { ...b, quant: { ...b.quant, center: b.quant.center.map((v, i) => v + shift[i]) } };
    const pos = new Float32Array(b.positions);
    for (let i = 0; i < pos.length; i += 3) {
      pos[i] += sx;
      pos[i + 1] += sy;
      pos[i + 2] += sz;
    }
    return { ...b, positions: pos };
  });
  const it = chunk.instances;
  let matrices = it.matrices;
  if (moved && it.count) {
    matrices = new Float32Array(it.matrices);
    for (let k = 0; k < it.count; k++) {
      matrices[k * 16 + 12] += sx;
      matrices[k * 16 + 13] += sy;
      matrices[k * 16 + 14] += sz;
    }
  }
  const p = chunk.products, base = m * ID_SPACE;
  return {
    ...chunk,
    bounds: chunk.bounds ? chunk.bounds.map((q) => q.map((v, i) => v + shift[i])) : chunk.bounds,
    batches,
    geometries: chunk.geometries.map((g) => ({ ...g, key: key(m, g.key) })),
    instances: { ...it, matrices, keys: Array.from(it.keys, (k) => key(m, k)) },
    products: { ...p, ids: Float64Array.from(p.ids, (id) => base + id) },
  };
}

// ------------------------------------------------------------------ queries

const DEFAULT_COUNT = (r) => r.count;

/** The ids of a structure (`tree()`) of model `m`, made the viewer's. */
function treeOf(nodes, m) {
  return nodes.map((n) => ({ ...n, id: globalId(m, n.id), model: m, children: treeOf(n.children ?? [], m) }));
}

/**
 * Rows of `group()` from several models, merged by their keys. A sum is null
 * where `apart` says that its values are in another unit in each model.
 */
function mergeGroups(results, by, apart = []) {
  const rows = new Map();
  for (const g of results) {
    for (const r of g.rows ?? []) {
      const k = JSON.stringify(r.keys);
      const have = rows.get(k);
      if (!have) rows.set(k, { ...r, sums: [...(r.sums ?? [])] });
      else {
        have.count += DEFAULT_COUNT(r);
        (r.sums ?? []).forEach((s, i) => (have.sums[i] = (have.sums[i] ?? 0) + (s ?? 0)));
      }
    }
  }
  const out = [...rows.values()].sort((a, b) => JSON.stringify(a.keys).localeCompare(JSON.stringify(b.keys)));
  if (apart.some(Boolean)) for (const r of out) r.sums = r.sums.map((s, i) => (apart[i] ? null : s));
  return { by, rows: out, sum: results[0]?.sum ?? [] };
}

/**
 * The data of every model open in a viewer (`viewer.data`), with the same
 * calls as an engine: `elements`, `group`, `tree`, `info`, `units`,
 * `properties`. With one model it is that model's engine, as it is. With more:
 * records carry `model` (its name) and the viewer's ids, counts add up, the
 * structure has one root per model, and `units` gives a field's unit only
 * when every model agrees (null when they differ; `models` lists each one's).
 * A sum of a field whose unit differs is null: 5 m and 5000 mm are not 5005.
 */
export class ModelData {
  constructor(viewer) {
    this.viewer = viewer;
  }
  get _list() {
    return this.viewer.models.filter((m) => m.engine && m.ready);
  }
  _one() {
    const list = this._list;
    return list.length <= 1 ? (list[0]?.engine ?? this.viewer.engine) : null;
  }
  _model(p) {
    const m = this.viewer.models.find((x) => x.index === modelIndex(p));
    if (!m?.engine) throw new Error(`no model holds id ${typeof p === "number" ? p : p?.id}`);
    return m;
  }

  /** `{entity, properties, units}` of a product (a handle or the viewer's id); `model` names its model when several are open. */
  async properties(p) {
    const m = this._model(p), r = await m.engine.properties(localId(p));
    return this.viewer.models.length > 1 ? { ...r, model: m.name } : r;
  }

  async elements(query = {}) {
    // "model" (its name) is the viewer's field, not the engine's
    const select = query.select && query.select.filter((f) => f !== "model");
    const one = this._one();
    if (one) {
      if (!query.select?.includes("model")) return one.elements(query);
      const name = this.viewer.models[0]?.name ?? null;
      return (await one.elements({ ...query, select })).map((r) => ({ ...r, model: name }));
    }
    const all = await Promise.all(this._list.map(async (m) => {
      const recs = await m.engine.elements(select ? { ...query, select } : query);
      return recs.map((r) => ({ ...r, ...(r.id != null ? { id: globalId(m.index, r.id) } : {}), model: m.name }));
    }));
    const out = all.flat();
    return query.limit ? out.slice(0, query.limit) : out;
  }

  async group(query = {}) {
    const one = this._one();
    if (one) return one.group(query);
    const fields = [query.sum ?? []].flat().flatMap((f) => f.split(",")).map((f) => f.trim());
    const units = fields.length ? await this.units(fields) : null;
    // an attribute (`elevation`, no set) is a length
    const apart = fields.map((f) => (f.includes(".") ? units.fields[f] : units.project.LENGTHUNIT) === null);
    return mergeGroups(await Promise.all(this._list.map((m) => m.engine.group(query))), query.by ?? [], apart);
  }

  /** The spatial structure; with several models, each model's projects under a node of its own (`{model, name, type: "", children}`). */
  async tree() {
    const one = this._one();
    if (one) return one.tree();
    return Promise.all(this._list.map(async (m) => ({ id: null, model: m.index, name: m.name, type: "", guid: null, children: treeOf(await m.engine.tree(), m.index) })));
  }

  async info() {
    const one = this._one();
    if (one) return one.info();
    const infos = await Promise.all(this._list.map(async (m) => ({ name: m.name, ...(await m.engine.info()) })));
    const types = {};
    for (const i of infos) for (const [t, n] of Object.entries(i.types ?? {})) types[t] = (types[t] ?? 0) + n;
    const schemas = [...new Set(infos.map((i) => i.schema))];
    return {
      schema: schemas.join(", "),
      entities: infos.reduce((a, i) => a + (i.entities ?? 0), 0),
      bytes: infos.reduce((a, i) => a + (i.bytes ?? 0), 0),
      type_count: Object.keys(types).length,
      types,
      models: infos,
    };
  }

  async units(fields = []) {
    const one = this._one();
    if (one) return one.units(fields);
    const all = await Promise.all(this._list.map(async (m) => ({ name: m.name, model: m.index, ...(await m.engine.units(fields)) })));
    const agree = (pick) => {
      const keys = new Set(all.flatMap((u) => Object.keys(pick(u) ?? {})));
      return Object.fromEntries([...keys].map((k) => {
        const vals = new Set(all.map((u) => pick(u)?.[k]).filter((x) => x != null));
        return [k, vals.size === 1 ? [...vals][0] : null];
      }));
    };
    return { project: agree((u) => u.project), fields: agree((u) => u.fields), models: all };
  }
}
