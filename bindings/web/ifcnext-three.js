// three.js meshes for IfcModel.meshes(): a whole model in two draw calls
// (opaque + transparent), with picking, highlighting and hiding per product.
//
//   import * as THREE from "three";
//   import { IfcScene } from "./ifcnext-three.js";
//   const view = new IfcScene(THREE, model.meshes());
//   scene.add(view.group);
//   const hit = raycaster.intersectObject(view.group)[0];
//   const product = view.pick(hit);            // {id, guid, type, name, ranges}
//   view.highlight(product, [245, 158, 11, 255]);
//   view.setVisible(view.byType("IFCSLAB"), false);

export class IfcScene {
  /** `THREE`: the three.js module (any r15x+). `geo`: the result of `IfcModel.meshes()`. */
  constructor(THREE, geo, { side = THREE.DoubleSide } = {}) {
    this.THREE = THREE;
    this.products = geo.products;
    this.offset = geo.offset;
    this.group = new THREE.Group();
    this.group.name = "ifc";
    this.batches = geo.batches.map((b, i) => {
      if (!b.indices.length) return null;
      const g = new THREE.BufferGeometry();
      g.setAttribute("position", new THREE.BufferAttribute(b.positions, 3));
      g.setAttribute("color", new THREE.BufferAttribute(b.colors, 4, true));
      g.setIndex(new THREE.BufferAttribute(b.indices, 1));
      g.computeBoundingBox();
      g.computeBoundingSphere();
      const transparent = i === 1;
      const material = new THREE.MeshLambertMaterial({
        vertexColors: true, flatShading: true, side, transparent, depthWrite: !transparent,
        // keep coplanar faces of different products from flickering
        polygonOffset: true, polygonOffsetFactor: 1, polygonOffsetUnits: 1,
      });
      const mesh = new THREE.Mesh(g, material);
      mesh.userData.batch = i;
      mesh.renderOrder = i;
      this.group.add(mesh);
      return { mesh, colors: b.colors.slice(), indices: b.indices.slice(), starts: [], owners: [] };
    });
    // triangle -> product: ranges are appended in order, so starts are sorted per batch
    this.products.forEach((p, k) => {
      for (const [b, , , t0] of p.ranges) {
        this.batches[b].starts.push(t0);
        this.batches[b].owners.push(k);
      }
    });
    this.byId = new Map(this.products.map((p) => [p.id, p]));
  }

  /** The product under a raycaster intersection (or null). */
  pick(hit) {
    const b = hit && this.batches[hit.object.userData.batch];
    if (!b || hit.faceIndex == null) return null;
    let lo = 0, hi = b.starts.length - 1;
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1;
      if (b.starts[mid] <= hit.faceIndex) lo = mid; else hi = mid - 1;
    }
    return this.products[b.owners[lo]] ?? null;
  }

  /** Products of one type (upper case, e.g. "IFCWALL"). */
  byType(type) {
    return this.products.filter((p) => p.type === type);
  }

  /** Paint products in `rgba` (0-255 x4), or back in their own colours with `null`. */
  highlight(products, rgba = null) {
    for (const p of [].concat(products ?? [])) {
      for (const [bi, v0, vn] of p.ranges) {
        const b = this.batches[bi], attr = b.mesh.geometry.attributes.color;
        if (rgba) for (let v = v0; v < v0 + vn; v++) attr.array.set(rgba, v * 4);
        else attr.array.set(b.colors.subarray(v0 * 4, (v0 + vn) * 4), v0 * 4);
        attr.needsUpdate = true;
      }
    }
  }

  /** Show or hide products (their triangles collapse; nothing is re-uploaded but the index). */
  setVisible(products, visible) {
    for (const p of [].concat(products ?? [])) {
      for (const [bi, , , t0, tn] of p.ranges) {
        const b = this.batches[bi], idx = b.mesh.geometry.index;
        if (visible) idx.array.set(b.indices.subarray(t0 * 3, (t0 + tn) * 3), t0 * 3);
        else idx.array.fill(0, t0 * 3, (t0 + tn) * 3);
        idx.needsUpdate = true;
      }
    }
  }

  /** World-space bounding box of the model. */
  box() {
    return new this.THREE.Box3().setFromObject(this.group);
  }

  dispose() {
    for (const b of this.batches) {
      if (!b) continue;
      b.mesh.geometry.dispose();
      b.mesh.material.dispose();
    }
    this.group.removeFromParent();
  }
}

// ---------------------------------------------------------------- streamed models
//
// A model that arrives in chunks (IfcModel.streamNext / IfcEngine.open): each
// chunk adds two meshes (opaque, transparent) and its instances go into one
// InstancedMesh per shared geometry, so a column placed 10 000 times is one
// draw call. A product is a small handle {id, type, chunk, row}.
//
//   const view = new IfcStreamScene(THREE);
//   scene.add(view.group);
//   engine.open(file, { onChunk: (c) => view.add(c) });
//   const p = view.pick(raycaster.intersectObject(view.group, true)[0]);
//   view.highlight(p, [245, 158, 11, 255]);
//   view.setVisible(view.byType("IFCSLAB"), false);

const ZERO = new Float32Array(16);

export class IfcStreamScene {
  constructor(THREE, { side = THREE.DoubleSide } = {}) {
    this.THREE = THREE;
    this.group = new THREE.Group();
    this.group.name = "ifc";
    this.chunks = [];
    this.geometries = new Map(); // key -> BufferGeometry
    this.instanced = new Map(); // key|transparent|chunk -> {mesh, count, capacity, chunk: Uint32Array, row: Uint32Array}
    this.types = new Map(); // type -> count
    this.triangles = 0;
    this.instanceCount = 0;
    const material = (transparent, vertexColors) => new THREE.MeshLambertMaterial({
      vertexColors, flatShading: true, side, transparent, depthWrite: !transparent,
      polygonOffset: true, polygonOffsetFactor: 1, polygonOffsetUnits: 1,
    });
    // shared by every chunk: one program, no per-chunk material state
    this.materials = [material(false, true), material(true, true), material(false, false), material(true, false)];
    // instance colours have no alpha: transparent instances get a fixed one
    this.materials[3].opacity = 0.5;
    this._m = new THREE.Matrix4();
    this._q = new THREE.Matrix4();
    this._c = new THREE.Color();
  }

  /** Add a decoded chunk. */
  add(chunk) {
    const THREE = this.THREE, ci = this.chunks.length, p = chunk.products;
    const c = { products: p, batches: [], backup: new Map() };
    this.chunks.push(c);
    for (let i = 0; i < p.count; i++) {
      const t = p.typeNames[p.type[i]];
      this.types.set(t, (this.types.get(t) ?? 0) + 1);
    }
    chunk.batches.forEach((b, bi) => {
      if (!b.indices.length) return c.batches.push(null);
      const g = new THREE.BufferGeometry();
      g.setAttribute("position", new THREE.BufferAttribute(b.positions, 3, !!b.quant));
      g.setAttribute("color", new THREE.BufferAttribute(b.colors, 4, true));
      g.setIndex(new THREE.BufferAttribute(b.indices, 1));
      const mesh = new THREE.Mesh(g, this.materials[bi]);
      if (b.quant) {
        mesh.position.fromArray(b.quant.center);
        mesh.scale.fromArray(b.quant.half);
      }
      g.computeBoundingSphere();
      mesh.matrixAutoUpdate = false;
      mesh.updateMatrix();
      mesh.renderOrder = bi;
      mesh.userData = { chunk: ci, batch: bi };
      this.group.add(mesh);
      // triangle -> row: rows come in triangle order within a batch
      const starts = [], rows = [];
      for (let r = 0; r < p.count; r++) {
        if (p.ranges[r * 8 + bi * 4 + 3]) {
          starts.push(p.ranges[r * 8 + bi * 4 + 2]);
          rows.push(r);
        }
      }
      c.batches.push({ mesh, starts: Uint32Array.from(starts), rows: Uint32Array.from(rows) });
      this.triangles += b.indices.length / 3;
    });
    for (const g of chunk.geometries) {
      const geo = new THREE.BufferGeometry();
      geo.setAttribute("position", new THREE.BufferAttribute(g.positions, 3, !!g.quant));
      geo.setIndex(new THREE.BufferAttribute(g.indices, 1));
      geo.userData.quant = g.quant;
      this.geometries.set(g.key, geo);
    }
    const it = chunk.instances;
    c.instances = [];
    for (let i = 0; i < it.count; i++) {
      const key = it.keys[i], geo = this.geometries.get(key);
      if (!geo) continue;
      const transparent = it.colors[i * 4 + 3] < 255;
      const slot = this._slot(key, geo, transparent, ci);
      const m = this._m.fromArray(it.matrices, i * 16);
      const q = geo.userData.quant;
      if (q) m.multiply(this._q.makeScale(...q.half).setPosition(...q.center));
      const n = slot.count++;
      slot.mesh.setMatrixAt(n, m);
      slot.mesh.setColorAt(n, this._c.setRGB(it.colors[i * 4] / 255, it.colors[i * 4 + 1] / 255, it.colors[i * 4 + 2] / 255));
      slot.chunk[n] = ci;
      slot.row[n] = it.products[i];
      c.instances.push([slot, n]);
      this.instanceCount++;
    }
    for (const s of new Set(c.instances.map(([slot]) => slot))) {
      s.mesh.count = s.count;
      s.mesh.instanceMatrix.needsUpdate = true;
      if (s.mesh.instanceColor) s.mesh.instanceColor.needsUpdate = true;
      s.mesh.computeBoundingSphere();
    }
    return c;
  }

  /**
   * The instance slot of a geometry in a chunk (per chunk, so it is culled
   * with the chunk's region): its InstancedMesh is replaced by one twice as
   * big when full.
   */
  _slot(key, geo, transparent, ci) {
    const THREE = this.THREE, id = `${key}|${transparent ? 1 : 0}|${ci}`;
    let s = this.instanced.get(id);
    if (!s) {
      s = { mesh: null, count: 0, capacity: 0, chunk: new Uint32Array(0), row: new Uint32Array(0), hidden: new Map(), painted: new Map() };
      this.instanced.set(id, s);
    }
    if (s.count < s.capacity) return s;
    const capacity = Math.max(16, s.capacity * 2);
    const mesh = new THREE.InstancedMesh(geo, this.materials[transparent ? 3 : 2], capacity);
    mesh.instanceMatrix.setUsage(THREE.DynamicDrawUsage);
    mesh.setColorAt(0, this._c.setRGB(1, 1, 1)); // creates instanceColor
    mesh.renderOrder = transparent ? 1 : 0;
    mesh.userData = { slot: s };
    const grow = (a) => { const b = new Uint32Array(capacity); b.set(a); return b; };
    if (s.mesh) {
      mesh.instanceMatrix.array.set(s.mesh.instanceMatrix.array);
      mesh.instanceColor.array.set(s.mesh.instanceColor.array);
      s.mesh.removeFromParent();
      s.mesh.dispose();
    }
    Object.assign(s, { mesh, capacity, chunk: grow(s.chunk), row: grow(s.row) });
    this.group.add(mesh);
    return s;
  }

  _handle(ci, row) {
    const p = this.chunks[ci]?.products;
    if (!p || row >= p.count) return null;
    return { id: p.ids[row], type: p.typeNames[p.type[row]], chunk: ci, row };
  }

  /** The product under a raycaster intersection (or null). */
  pick(hit) {
    if (!hit) return null;
    const u = hit.object.userData;
    if (u.slot) return hit.instanceId == null ? null : this._handle(u.slot.chunk[hit.instanceId], u.slot.row[hit.instanceId]);
    const b = this.chunks[u.chunk]?.batches[u.batch];
    if (!b || hit.faceIndex == null) return null;
    let lo = 0, hi = b.starts.length - 1;
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1;
      if (b.starts[mid] <= hit.faceIndex) lo = mid; else hi = mid - 1;
    }
    return this._handle(u.chunk, b.rows[lo]);
  }

  /** Every product (handles). */
  products() {
    const out = [];
    this.chunks.forEach((c, ci) => { for (let r = 0; r < c.products.count; r++) out.push(this._handle(ci, r)); });
    return out;
  }

  /** Products of one type (upper case, e.g. "IFCWALL"). */
  byType(type) {
    const out = [];
    this.chunks.forEach((c, ci) => {
      const t = c.products.typeNames.indexOf(type);
      if (t < 0) return;
      for (let r = 0; r < c.products.count; r++) if (c.products.type[r] === t) out.push(this._handle(ci, r));
    });
    return out;
  }

  /** The first product of a type (or null). */
  first(type) {
    for (let ci = 0; ci < this.chunks.length; ci++) {
      const p = this.chunks[ci].products, t = p.typeNames.indexOf(type);
      if (t < 0) continue;
      const r = p.type.indexOf(t);
      if (r >= 0) return this._handle(ci, r);
    }
    return null;
  }

  /** RGBA (0-255) a product is drawn in, before any highlight. */
  colorOf(p) {
    const c = this.chunks[p.chunk], pr = c.products;
    for (let bi = 0; bi < 2; bi++) {
      const r = (p.row * 8 + bi * 4);
      if (pr.ranges[r + 3]) {
        const a = c.batches[bi].mesh.geometry.attributes.color.array, v = pr.ranges[r];
        const saved = c.backup.get(`c${bi}|${p.row}`);
        return saved ? [...saved.subarray(0, 4)] : [...a.subarray(v * 4, v * 4 + 4)];
      }
    }
    const [first, n] = [pr.instances[p.row * 2], pr.instances[p.row * 2 + 1]];
    if (n) {
      const [slot, i] = this._instance(p.chunk, first);
      const col = slot.painted.get(i) ?? slot.mesh.instanceColor.array.subarray(i * 3, i * 3 + 3);
      return [...col].map((x) => Math.round(x * 255)).concat(255);
    }
    return [200, 200, 200, 255];
  }

  _instance(ci, k) {
    return this.chunks[ci].instances[k];
  }

  /** Paint products in `rgba` (0-255 x4), or back in their own colours with `null`. */
  highlight(products, rgba = null) {
    for (const p of [].concat(products ?? [])) {
      if (!p) continue;
      const c = this.chunks[p.chunk], pr = c.products;
      for (let bi = 0; bi < 2; bi++) {
        const r = p.row * 8 + bi * 4, [v0, vn] = [pr.ranges[r], pr.ranges[r + 1]];
        if (!pr.ranges[r + 3]) continue;
        const attr = c.batches[bi].mesh.geometry.attributes.color, key = `c${bi}|${p.row}`;
        if (rgba) {
          if (!c.backup.has(key)) c.backup.set(key, attr.array.slice(v0 * 4, (v0 + vn) * 4));
          for (let v = v0; v < v0 + vn; v++) attr.array.set(rgba, v * 4);
        } else if (c.backup.has(key)) {
          attr.array.set(c.backup.get(key), v0 * 4);
          c.backup.delete(key);
        }
        attr.addUpdateRange?.(v0 * 4, vn * 4);
        attr.needsUpdate = true;
      }
      const [first, n] = [pr.instances[p.row * 2], pr.instances[p.row * 2 + 1]];
      for (let k = first; k < first + n; k++) {
        const [slot, i] = this._instance(p.chunk, k), col = slot.mesh.instanceColor;
        if (rgba) {
          if (!slot.painted.has(i)) slot.painted.set(i, col.array.slice(i * 3, i * 3 + 3));
          col.array.set([rgba[0] / 255, rgba[1] / 255, rgba[2] / 255], i * 3);
        } else if (slot.painted.has(i)) {
          col.array.set(slot.painted.get(i), i * 3);
          slot.painted.delete(i);
        }
        col.needsUpdate = true;
      }
    }
  }

  /** Show or hide products. */
  setVisible(products, visible) {
    for (const p of [].concat(products ?? [])) {
      if (!p) continue;
      const c = this.chunks[p.chunk], pr = c.products;
      for (let bi = 0; bi < 2; bi++) {
        const r = p.row * 8 + bi * 4, [t0, tn] = [pr.ranges[r + 2], pr.ranges[r + 3]];
        if (!tn) continue;
        const idx = c.batches[bi].mesh.geometry.index, key = `i${bi}|${p.row}`;
        if (!visible) {
          if (!c.backup.has(key)) c.backup.set(key, idx.array.slice(t0 * 3, (t0 + tn) * 3));
          idx.array.fill(0, t0 * 3, (t0 + tn) * 3);
        } else if (c.backup.has(key)) {
          idx.array.set(c.backup.get(key), t0 * 3);
          c.backup.delete(key);
        }
        idx.needsUpdate = true;
      }
      const [first, n] = [pr.instances[p.row * 2], pr.instances[p.row * 2 + 1]];
      for (let k = first; k < first + n; k++) {
        const [slot, i] = this._instance(p.chunk, k), m = slot.mesh.instanceMatrix;
        if (!visible) {
          if (!slot.hidden.has(i)) slot.hidden.set(i, m.array.slice(i * 16, i * 16 + 16));
          m.array.set(ZERO, i * 16);
        } else if (slot.hidden.has(i)) {
          m.array.set(slot.hidden.get(i), i * 16);
          slot.hidden.delete(i);
        }
        m.needsUpdate = true;
      }
    }
  }

  /** World-space bounding box of what has arrived. */
  box() {
    const box = new this.THREE.Box3(), b = new this.THREE.Box3();
    // chunks added since the last render have no world matrix yet
    this.group.updateMatrixWorld(true);
    for (const o of this.group.children) {
      if (o.isInstancedMesh) {
        if (!o.count) continue;
        o.computeBoundingBox();
        b.copy(o.boundingBox);
      } else {
        if (!o.geometry.boundingBox) o.geometry.computeBoundingBox();
        b.copy(o.geometry.boundingBox);
      }
      box.union(b.applyMatrix4(o.matrixWorld));
    }
    return box;
  }

  dispose() {
    for (const o of this.group.children) {
      if (o.isInstancedMesh) o.dispose();
      else o.geometry.dispose();
    }
    for (const g of this.geometries.values()) g.dispose();
    for (const m of this.materials) m.dispose();
    this.group.removeFromParent();
  }
}

// ---------------------------------------------------------------- tiled models
//
// IfcTileScene draws a model of any size without ever blocking the page:
//
// * Tiles are known before they are loaded (bounds, triangles, types: the
//   engine's manifest), so the model is framed and listed at once, and only
//   the tiles in view are asked for (`load`), nearest and most important first.
// * Rendering keeps a time budget. A frame draws as many triangles as the GPU
//   draws in `frameMs` (timed on the GPU where it can be), important tiles first, into an
//   accumulation buffer; while the camera rests, the next frames add the rest
//   on top until the picture is complete, then drawing stops altogether.
// * Memory has a budget: tiles out of view the longest are dropped from the
//   GPU (`load` brings them back), and no geometry is kept in JavaScript
//   once uploaded.
// * Picking reads one pixel of an id pass on the GPU, at any model size.
//
//   IfcTileScene.warm(THREE, renderer, scene, camera);  // once, at start-up
//   const view = new IfcTileScene(THREE, { load: (i) => engine.tile(i) });
//   scene.add(view.group);
//   view.setManifest(manifest);                         // from IfcEngine.open's onManifest
//   renderer.setAnimationLoop(() => view.render(renderer, scene, camera));
//   const p = view.pickAt(renderer, camera, x, y);      // {id, type, tile, row} or null

const MB = 1 << 20;

export class IfcTileScene {
  /**
   * `load(i)`: tile `i` read back (a promise of a decoded chunk, e.g.
   * `engine.tile`). With it, tiles out of view are dropped over `memory` and
   * brought back, and no geometry stays in JavaScript once it is on the GPU:
   * hiding and painting read the tile again. `memory`: bytes of geometry to
   * keep (default 1.5 GB). `onNeed(i)` (older): load tile `i` and call
   * `addTile` with it.
   */
  constructor(THREE, { side = THREE.DoubleSide, load = null, onNeed = null, memory = 1536 * MB, reloadable = !!(load || onNeed), loads = 4 } = {}) {
    this.THREE = THREE;
    this.load = load;
    this.onNeed = onNeed ?? (load && ((i) => load(i).then((c) => this.addTile(i, c))));
    this.memory = memory;
    this._rebuild = new Set(); // tiles whose hidden or painted products changed
    this._rebuilding = 0;
    this.typeColors = new Map(); // type -> [r, g, b], as first seen
    this.reloadable = reloadable;
    this.maxLoads = loads;
    this.group = new THREE.Group();
    this.group.name = "ifc";
    this.tiles = [];
    this.geometries = new Map(); // shared geometry key -> BufferGeometry
    this.geomTile = new Map(); // shared geometry key -> tile that defines it
    this.hiddenTypes = new Set();
    this.hiddenRows = new Map(); // tile -> rows hidden one by one
    this.isolated = null; // tile -> rows shown, the rest hidden; null: none isolated
    this.hiddenIds = new Set(); // STEP ids hidden, in tiles loaded or not
    this.isolatedIds = null; // STEP ids shown, the rest hidden; null: none isolated
    this.bytes = 0;
    this.loading = 0;
    this.frame = 0;
    // triangles per frame, adapted to what the GPU draws in a frame
    this.budget = 3e6;
    this.frameMs = 10; // GPU time a frame may take
    // bytes sent to the GPU per frame, adapted to the time it takes
    this.uploadBudget = 16 * MB;
    this.dirty = true;
    const material = (transparent, vertexColors) => new THREE.MeshLambertMaterial({
      vertexColors, flatShading: true, side, transparent, depthWrite: !transparent,
      polygonOffset: true, polygonOffsetFactor: 1, polygonOffsetUnits: 1,
    });
    this.materials = [material(false, true), material(true, true), material(false, false), material(true, false)];
    this.materials[3].opacity = 0.5;
    // ghosting (setGhost): the painted products drawn as they are, the rest faded in a
    // grey see-through pass after them, with materials of their own
    this._ghost = { on: false, uniforms: { uGhostSel: { value: new THREE.Vector3(-9, -9, -9) }, uGhostOn: { value: 0 }, uGhostColor: { value: new THREE.Color(0.62, 0.65, 0.69) }, uGhostTint: { value: 0 }, uGhostAlpha: { value: 0.25 } } };
    this.ghostMaterials = this.materials.map((m) => {
      const g = m.clone();
      g.transparent = true;
      g.depthWrite = false;
      g.defines = { IFC_GHOST: "" };
      return g;
    });
    for (const m of [...this.materials, ...this.ghostMaterials]) this._ghostable(m);
    this._ghostOf = new Map(this.materials.map((m, i) => [m, this.ghostMaterials[i]]));
    this._v = { size: new THREE.Vector2(), m: new THREE.Matrix4(), q: new THREE.Matrix4(), c: new THREE.Color(), box: new THREE.Box3(), p: new THREE.Vector3(), f: new THREE.Frustum(), pm: new THREE.Matrix4() };
    this._cam = { world: new THREE.Matrix4(), proj: new THREE.Matrix4(), w: 0, h: 0 };
    this._plan = [];
    this._cursor = 0;
  }

  // ------------------------------------------------------------ tiles

  /** The tiles of a model (IfcEngine manifest); more may be added later with `addTile`. */
  setManifest(m) {
    this.manifest = m;
    m.tiles.forEach((meta, i) => this._tile(i, meta));
    this.dirty = true;
  }

  /** Tiles known ahead (bounds, size, types) of another model of the same view, from index `base` on (see `setManifest`). */
  addMetas(base, metas) {
    metas.forEach((meta, i) => this._tile(base + i, meta));
    this.dirty = true;
  }

  _tile(i, meta) {
    let t = this.tiles[i];
    if (!t) {
      t = this.tiles[i] = { i, meta: null, state: "none", drawables: [], bytes: 0, used: 0, paint: new Map(), hidden: new Set(), box: null };
    }
    if (meta && !t.meta) {
      t.meta = meta;
      if (meta.bounds) t.box = new this.THREE.Box3(new this.THREE.Vector3(...meta.bounds[0]), new this.THREE.Vector3(...meta.bounds[1]));
      for (const k of meta.defines ?? []) if (!this.geomTile.has(k)) this.geomTile.set(k, i);
    }
    return t;
  }

  /** Counts of products by type over every tile known (loaded or not). */
  types() {
    const out = new Map();
    for (const t of this.tiles) for (const [k, n] of Object.entries(t?.meta?.types ?? {})) out.set(k, (out.get(k) ?? 0) + n);
    return out;
  }

  /** Triangles of every tile known, and of those on the GPU. */
  triangles() {
    let all = 0, resident = 0;
    for (const t of this.tiles) {
      if (!t?.meta) continue;
      const n = t.meta.triangles + (t.meta.instanceTriangles ?? 0);
      all += n;
      if (t.state === "ready") resident += n;
    }
    return { all, resident };
  }

  /** Add tile `i` (a decoded chunk); `meta` when it was not in the manifest. */
  addTile(i, chunk, meta = null) {
    const THREE = this.THREE;
    if (this.disposed) return;
    const t = this._tile(i, meta);
    if (t.state === "ready") return;
    for (const g of chunk.geometries) {
      this.geomTile.set(g.key, i);
      if (this.geometries.has(g.key)) continue;
      const geo = new THREE.BufferGeometry();
      geo.setAttribute("position", new THREE.BufferAttribute(g.positions, 3, !!g.quant).onUpload(dropArray));
      geo.setIndex(new THREE.BufferAttribute(g.indices, 1).onUpload(dropArray));
      geo.userData.quant = g.quant;
      geo.userData.triangles = g.indices.length / 3;
      geo.computeBoundingSphere(); // before the positions leave for the GPU
      geo.computeBoundingBox(); // for the boxes of the products that place it
      this.geometries.set(g.key, geo);
    }
    // instances of a geometry defined by a tile not loaded yet: load that one first
    const it = chunk.instances, missing = new Set();
    for (let k = 0; k < it.count; k++) if (!this.geometries.has(it.keys[k])) missing.add(it.keys[k]);
    if (missing.size) {
      t.state = "waiting";
      t.chunk = chunk;
      for (const key of missing) {
        const d = this.geomTile.get(key);
        if (d != null && d !== i) this._request(this._tile(d));
      }
      return;
    }
    t.chunk = null;
    // the product tables are copied: nothing else of the chunk's buffer is kept
    // once its arrays are on the GPU
    const p = chunk.products;
    t.products = { count: p.count, typeNames: p.typeNames, ids: p.ids, type: p.type.slice(), ranges: p.ranges.slice(), instances: p.instances.slice() };
    // ids and types stay when the tile is dropped: products can still be named, selected by id and boxed
    t.index = { count: p.count, typeNames: p.typeNames, ids: p.ids, type: t.products.type };
    // the box of each product, while the positions are still here (kept when the tile is dropped)
    t.boxes ??= this._productBoxes(chunk);
    t.drawables = [];
    t.bytes = 0;
    t.hidden.clear();
    t.typesStale = false;
    const hide = this._hides(t);
    for (let r = 0; r < p.count; r++) if (hide(r)) t.hidden.add(r);
    this._typeColors(chunk);
    // without `load` nothing can be read again: keep the original colours and indices
    t.keep = this.load ? null : chunk.batches.map((b) => ({ colors: b.colors.slice(), indices: b.indices.slice() }));
    chunk.batches.forEach((b, bi) => {
      if (!b.indices.length) return;
      this._bake(t, bi, b);
      const g = new THREE.BufferGeometry();
      g.setAttribute("position", new THREE.BufferAttribute(b.positions, 3, !!b.quant).onUpload(dropArray));
      g.setAttribute("color", new THREE.BufferAttribute(b.colors, 4, true).onUpload(dropArray));
      g.setIndex(new THREE.BufferAttribute(b.indices, 1).onUpload(dropArray));
      const mesh = new THREE.Mesh(g, this.materials[bi]);
      if (b.quant) {
        mesh.position.fromArray(b.quant.center);
        mesh.scale.fromArray(b.quant.half);
      }
      mesh.matrixAutoUpdate = false;
      mesh.updateMatrix();
      mesh.updateMatrixWorld();
      // culled by tile, not by mesh; three still wants a sphere (to sort
      // objects): the tile's, with no pass over the vertices
      mesh.frustumCulled = false;
      if (b.quant) g.boundingSphere = new THREE.Sphere(new THREE.Vector3(), Math.sqrt(3)); // normalised -1..1
      else if (t.box) g.boundingSphere = t.box.getBoundingSphere(new THREE.Sphere());
      else g.computeBoundingSphere();
      // vertex -> row: rows come in vertex order within a batch
      const vstarts = [], rows = [];
      for (let r = 0; r < p.count; r++) {
        if (p.ranges[r * 8 + bi * 4 + 3]) {
          vstarts.push(p.ranges[r * 8 + bi * 4]);
          rows.push(r);
        }
      }
      const bytes = b.positions.byteLength + b.colors.byteLength + b.indices.byteLength;
      this._addDrawable(t, { mesh, batch: bi, transparent: bi === 1, triangles: b.indices.length / 3, bytes, vstarts: Uint32Array.from(vstarts), rows: Uint32Array.from(rows) });
    });
    // instances, one InstancedMesh per geometry and transparency
    const groups = new Map();
    for (let k = 0; k < it.count; k++) {
      const id = `${it.keys[k]}|${it.colors[k * 4 + 3] < 255 ? 1 : 0}`;
      (groups.get(id) ?? groups.set(id, []).get(id)).push(k);
    }
    t.instRef = new Int32Array(it.count * 2);
    const { m, q, c } = this._v;
    for (const [id, list] of groups) {
      // the key as the chunk has it (a number, or a name of another model's: "1:123")
      const geo = this.geometries.get(it.keys[list[0]]), transparent = id.endsWith("|1");
      const mesh = new THREE.InstancedMesh(geo, this.materials[transparent ? 3 : 2], list.length);
      const rows = new Uint32Array(list.length), qu = geo.userData.quant;
      list.forEach((k, n) => {
        m.fromArray(it.matrices, k * 16);
        if (qu) m.multiply(q.makeScale(...qu.half).setPosition(...qu.center));
        mesh.setMatrixAt(n, m);
        mesh.setColorAt(n, c.setRGB(it.colors[k * 4] / 255, it.colors[k * 4 + 1] / 255, it.colors[k * 4 + 2] / 255));
        rows[n] = it.products[k];
      });
      mesh.frustumCulled = false;
      mesh.matrixAutoUpdate = false;
      const d = this._addDrawable(t, { mesh, instanced: true, transparent, triangles: list.length * geo.userData.triangles, bytes: list.length * 76, rows });
      list.forEach((k, n) => {
        t.instRef[k * 2] = d;
        t.instRef[k * 2 + 1] = n;
      });
    }
    t.state = "ready";
    t.used = this.frame;
    this.bytes += t.bytes;
    this._rebuild.delete(t); // baked in above
    this._syncInstances(t);
    this.dirty = true;
    // tiles that waited for a geometry of this one: one per task, not all now
    const waiting = this.tiles.filter((w) => w?.state === "waiting" && w.chunk);
    const next = () => {
      const w = waiting.shift();
      if (!w) return;
      if (w.state === "waiting" && w.chunk) this.addTile(w.i, w.chunk);
      setTimeout(next);
    };
    if (waiting.length) setTimeout(next);
  }

  /** `Float32Array` of `min xyz, max xyz` per product row of a chunk (empty rows: min > max). */
  _productBoxes(chunk) {
    const THREE = this.THREE, p = chunk.products, it = chunk.instances, out = new Float32Array(p.count * 6);
    for (let r = 0; r < p.count; r++) out.set([Infinity, Infinity, Infinity, -Infinity, -Infinity, -Infinity], r * 6);
    const add = (r, x, y, z) => {
      const o = r * 6;
      if (x < out[o]) out[o] = x;
      if (y < out[o + 1]) out[o + 1] = y;
      if (z < out[o + 2]) out[o + 2] = z;
      if (x > out[o + 3]) out[o + 3] = x;
      if (y > out[o + 4]) out[o + 4] = y;
      if (z > out[o + 5]) out[o + 5] = z;
    };
    chunk.batches.forEach((b, bi) => {
      const pos = b.positions, q = b.quant;
      const [cx, cy, cz] = q?.center ?? [0, 0, 0], [hx, hy, hz] = q ? q.half.map((h) => h / 32767) : [1, 1, 1];
      for (let r = 0; r < p.count; r++) {
        const at = r * 8 + bi * 4;
        if (!p.ranges[at + 3]) continue;
        const end = (p.ranges[at] + p.ranges[at + 1]) * 3;
        for (let i = p.ranges[at] * 3; i < end; i += 3) add(r, cx + pos[i] * hx, cy + pos[i + 1] * hy, cz + pos[i + 2] * hz);
      }
    });
    const m = new THREE.Matrix4(), q = new THREE.Matrix4(), box = new THREE.Box3();
    for (let k = 0; k < it.count; k++) {
      const geo = this.geometries.get(it.keys[k]);
      if (!geo?.boundingBox) continue;
      m.fromArray(it.matrices, k * 16);
      const qu = geo.userData.quant;
      if (qu) m.multiply(q.makeScale(...qu.half).setPosition(...qu.center));
      box.copy(geo.boundingBox).applyMatrix4(m);
      add(it.products[k], box.min.x, box.min.y, box.min.z);
      add(it.products[k], box.max.x, box.max.y, box.max.z);
    }
    return out;
  }

  /**
   * The box of products (handles): the union of their own boxes, known once
   * their tile was loaded; a tile not loaded yet gives its whole box.
   */
  boxOf(handles) {
    const THREE = this.THREE, box = new THREE.Box3(), v = this._v.p;
    for (const h of [].concat(handles ?? [])) {
      const t = h && this.tiles[h.tile];
      if (!t) continue;
      const b = t.boxes, o = h.row * 6;
      if (b && b[o] <= b[o + 3]) {
        box.expandByPoint(v.set(b[o], b[o + 1], b[o + 2]));
        box.expandByPoint(v.set(b[o + 3], b[o + 4], b[o + 5]));
      } else if (t.box) box.union(t.box);
    }
    return box;
  }

  /**
   * Products in a rectangle of the canvas (CSS pixels, any corner order), as
   * handles. `window`: those whose box lies wholly inside, seen or hidden
   * behind others; `crossing`: also those the rectangle touches, as drawn
   * (what shows in it). Hidden products and those cut away by a section are
   * left out.
   */
  productsInRect(renderer, camera, x0, y0, x1, y1, { crossing = false } = {}) {
    const THREE = this.THREE, canvas = renderer.domElement.getBoundingClientRect();
    const [ax, bx] = [Math.min(x0, x1), Math.max(x0, x1)], [ay, by] = [Math.min(y0, y1), Math.max(y0, y1)];
    // the rectangle in normalised device coordinates
    const nx0 = (ax / canvas.width) * 2 - 1, nx1 = (bx / canvas.width) * 2 - 1;
    const ny0 = 1 - (by / canvas.height) * 2, ny1 = 1 - (ay / canvas.height) * 2;
    camera.updateMatrixWorld();
    const vp = new THREE.Matrix4().multiplyMatrices(camera.projectionMatrix, camera.matrixWorldInverse);
    const planes = renderer.clippingPlanes ?? [], corner = new THREE.Vector3(), cbox = new THREE.Box3();
    // whether a box lies wholly inside the rectangle (and in front of the camera)
    const inside = (b, o) => {
      for (let i = 0; i < 8; i++) {
        corner.set(i & 1 ? b[o + 3] : b[o], i & 2 ? b[o + 4] : b[o + 1], i & 4 ? b[o + 5] : b[o + 2]);
        const w = vp.elements[3] * corner.x + vp.elements[7] * corner.y + vp.elements[11] * corner.z + vp.elements[15];
        if (w <= 0) return false;
        corner.applyMatrix4(vp);
        if (corner.x < nx0 || corner.x > nx1 || corner.y < ny0 || corner.y > ny1) return false;
      }
      return true;
    };
    const cut = (b, o) => {
      if (!planes.length) return false;
      cbox.min.set(b[o], b[o + 1], b[o + 2]);
      cbox.max.set(b[o + 3], b[o + 4], b[o + 5]);
      // wholly on the cut-away side of one plane
      return planes.some((pl) => {
        corner.set(pl.normal.x > 0 ? cbox.max.x : cbox.min.x, pl.normal.y > 0 ? cbox.max.y : cbox.min.y, pl.normal.z > 0 ? cbox.max.z : cbox.min.z);
        return pl.distanceToPoint(corner) < 0;
      });
    };
    const out = [], seen = new Set();
    const push = (t, r) => {
      const key = t.i * 4294967296 + r;
      if (seen.has(key)) return;
      seen.add(key);
      out.push(this._handle(t, r));
    };
    for (const t of this.tiles) {
      if (t?.state !== "ready" || t.off || !t.boxes || !t.products) continue;
      const hide = this._hides(t), b = t.boxes;
      for (let r = 0; r < t.products.count; r++) {
        const o = r * 6;
        if (b[o] > b[o + 3] || hide(r) || cut(b, o) || !inside(b, o)) continue;
        push(t, r);
      }
    }
    if (crossing && bx - ax >= 1 && by - ay >= 1) for (const h of this._pickRect(renderer, camera, ax, ay, bx, by)) push(this.tiles[h.tile], h.row);
    return out;
  }

  /** The products drawn in a rectangle (CSS pixels): one pick pass at most 512 x 512, read back at once. */
  _pickRect(renderer, camera, ax, ay, bx, by) {
    const THREE = this.THREE, canvas = renderer.domElement.getBoundingClientRect();
    const w = bx - ax, h = by - ay, k = Math.min(1, 512 / Math.max(w, h));
    const sw = Math.max(1, Math.round(w * k)), sh = Math.max(1, Math.round(h * k));
    this._rectRT ??= new THREE.WebGLRenderTarget(1, 1, { type: THREE.FloatType, depthBuffer: true });
    this._rectRT.setSize(sw, sh);
    const v = camera.view?.enabled ? { ...camera.view } : null;
    const [fw, fh, ox, oy] = v ? [v.fullWidth, v.fullHeight, v.offsetX, v.offsetY] : [canvas.width, canvas.height, 0, 0];
    camera.setViewOffset(fw, fh, ox + ax, oy + ay, w, h);
    // only the tiles the rectangle sees are drawn
    camera.updateMatrixWorld();
    const f = this._v.f.setFromProjectionMatrix(this._v.pm.multiplyMatrices(camera.projectionMatrix, camera.matrixWorldInverse));
    const list = [];
    for (const t of this.tiles) if (t?.state === "ready" && !t.off && (!t.box || f.intersectsBox(t.box))) for (const d of t.drawables) list.push(d);
    if (!list.length) {
      if (v) camera.setViewOffset(v.fullWidth, v.fullHeight, v.offsetX, v.offsetY, v.width, v.height);
      else camera.clearViewOffset();
      return [];
    }
    const others = this.group.children.filter((o) => o.visible);
    for (const o of others) o.visible = false;
    const materials = list.map((d, i) => {
      const saved = d.mesh.material;
      d.mesh.material = this._pickMaterial(d.transparent, i + 1);
      d.mesh.visible = true;
      return saved;
    });
    const px = new Float32Array(sw * sh * 4), cc = renderer.getClearColor(new THREE.Color()), ca = renderer.getClearAlpha();
    renderer.setRenderTarget(this._rectRT);
    renderer.setClearColor(0x000000, 0);
    renderer.clear();
    renderer.render(this.group, camera);
    renderer.readRenderTargetPixels(this._rectRT, 0, 0, sw, sh, px);
    renderer.setRenderTarget(null);
    renderer.setClearColor(cc, ca);
    list.forEach((d, i) => {
      d.mesh.material = materials[i];
      d.mesh.visible = false;
    });
    for (const o of others) o.visible = true;
    if (v) camera.setViewOffset(v.fullWidth, v.fullHeight, v.offsetX, v.offsetY, v.width, v.height);
    else camera.clearViewOffset();
    this.dirty = true;
    const found = new Map();
    for (let i = 0; i < px.length; i += 4) {
      const d = list[Math.round(px[i]) - 1];
      if (!d) continue;
      const id = Math.round(px[i + 1]), key = `${Math.round(px[i])}:${id}`;
      if (found.has(key)) continue;
      let row;
      if (d.instanced) row = d.rows[id];
      else {
        let lo = 0, hi = d.vstarts.length - 1;
        while (lo < hi) {
          const mid = (lo + hi + 1) >> 1;
          if (d.vstarts[mid] <= id) lo = mid; else hi = mid - 1;
        }
        row = d.rows[lo];
      }
      found.set(key, { tile: d.tile.i, row });
    }
    return [...found.values()];
  }

  _addDrawable(t, d) {
    d.mesh.userData.drawable = d;
    d.tile = t;
    d.uploaded = false;
    d.mesh.visible = false;
    t.drawables.push(d);
    t.bytes += d.bytes;
    this.group.add(d.mesh);
    return t.drawables.length - 1;
  }

  _evict(t) {
    t.keep = null;
    for (const d of t.drawables) {
      d.mesh.removeFromParent();
      if (d.instanced) d.mesh.dispose();
      else d.mesh.geometry.dispose();
    }
    this.bytes -= t.bytes;
    t.drawables = [];
    t.products = null;
    t.instRef = null;
    t.bytes = 0;
    t.state = "evicted";
  }

  _request(t) {
    if (this.disposed || !this.onNeed || t.state === "loading" || t.state === "ready" || t.state === "waiting") return;
    t.state = "loading";
    this.loading++;
    Promise.resolve(this.onNeed(t.i))
      .catch((e) => {
        if (this.disposed) return; // the model was closed meanwhile
        console.warn(`tile ${t.i}:`, e);
        t.state = "failed";
        t.retry = performance.now() + 2000;
      })
      .finally(() => {
        this.loading--;
        if (t.state === "loading") t.state = "none";
        this.dirty = true;
        this._pump();
      });
  }

  /**
   * Keep `loads` tiles loading, without waiting for a frame: those in view
   * first (most important first), then, while memory allows, the rest by
   * distance, so turning around later finds them already here.
   */
  _pump() {
    if (this.disposed || !this.onNeed) return;
    const now = performance.now();
    const want = (t) => t && (t.state === "none" || t.state === "evicted" || (t.state === "failed" && now > t.retry));
    for (const t of this._seen ?? []) {
      if (this.loading >= this.maxLoads) return;
      if (!want(t)) continue;
      // the tiles defining its shared geometries first: it waits for them anyway
      for (const k of t.meta?.uses ?? []) {
        const d = this.geomTile.get(k);
        if (d != null && !this.geometries.has(k) && want(this.tiles[d]) && this.loading < this.maxLoads) this._request(this.tiles[d]);
      }
      if (this.loading < this.maxLoads && want(t)) this._request(t);
    }
    if (this.bytes > this.memory * 0.8 || !this._eye) return;
    const rest = this.tiles.filter((t) => want(t) && !t.off && !this._seenSet?.has(t) && t.box);
    rest.sort((a, b) => a.box.distanceToPoint(this._eye) - b.box.distanceToPoint(this._eye));
    for (const t of rest) {
      if (this.loading >= this.maxLoads) return;
      this._request(t);
    }
  }

  // ------------------------------------------------------------ drawing

  _viewChanged(renderer, camera) {
    const c = this._cam, size = renderer.getDrawingBufferSize(this._v.size);
    const changed = this.dirty || !c.world.equals(camera.matrixWorld) || !c.proj.equals(camera.projectionMatrix) || c.w !== size.x || c.h !== size.y;
    c.world.copy(camera.matrixWorld);
    c.proj.copy(camera.projectionMatrix);
    c.w = size.x;
    c.h = size.y;
    return changed;
  }

  /** What to draw, in order: tiles in view by importance; opaque first, transparent far to near. */
  _replan(camera) {
    const { f, pm, box } = this._v, eye = camera.getWorldPosition(this._v.p).clone();
    this._eye = eye;
    f.setFromProjectionMatrix(pm.multiplyMatrices(camera.projectionMatrix, camera.matrixWorldInverse));
    const seen = [];
    for (const t of this.tiles) {
      if (!t || t.off) continue;
      if (!t.box) {
        // no box (an empty tile, or an old cache): drawn last, never culled
        t.score = 0;
        t.dist = 0;
        seen.push(t);
        continue;
      }
      if (!f.intersectsBox(t.box)) continue;
      const d = Math.max(t.box.distanceToPoint(eye), 1e-3), r = t.box.getSize(box.min.clone()).length() / 2;
      // bigger on screen first; the building's structure before its contents
      t.score = (r / d) * [4, 2, 1][t.meta.rank ?? 1];
      t.dist = d;
      seen.push(t);
    }
    seen.sort((a, b) => b.score - a.score);
    this._seen = seen;
    this._seenSet = new Set(seen);
    const opaque = [], transparent = [];
    for (const t of seen) {
      if (t.state !== "ready") continue;
      for (const d of t.drawables) (d.transparent ? transparent : opaque).push(d);
    }
    transparent.sort((a, b) => b.tile.dist - a.tile.dist);
    this._plan = opaque.concat(transparent);
    this._cursor = 0;
  }

  /**
   * Draw a frame within the budget (call instead of `renderer.render`). Returns
   * whether the picture is complete. The rest of `scene` (lights, background,
   * other objects) is drawn too.
   */
  render(renderer, scene, camera) {
    const THREE = this.THREE, now = performance.now();
    this.frame++;
    camera.updateMatrixWorld();
    this._renderer = renderer;
    if (!this._warmed) this._warm(renderer, scene, camera);
    const changed = this._viewChanged(renderer, camera);
    this._adapt(renderer, now);
    if (changed) {
      this.dirty = false;
      this._replan(camera);
      this._pump();
    } else if (this._cursor >= this._plan.length) {
      return true; // complete: nothing to do until something changes
    }
    // the next drawables within the triangle and upload budgets
    let tris = 0, upload = 0;
    const from = this._cursor;
    for (const d of this.group.children) d.visible = false;
    while (this._cursor < this._plan.length) {
      const d = this._plan[this._cursor];
      if (this._cursor > from && (tris + d.triangles > this.budget || (!d.uploaded && upload + d.bytes > this.uploadBudget))) break;
      if (!d.uploaded) {
        upload += d.bytes;
        d.uploaded = true;
      }
      d.mesh.visible = true;
      d.tile.used = this.frame;
      tris += d.triangles;
      this._cursor++;
    }
    this._drewFull = tris >= this.budget * 0.8;
    // into the accumulation buffer, cleared when the view changed
    const size = renderer.getDrawingBufferSize(this._v.size);
    if (!this._acc || this._acc.width !== size.x || this._acc.height !== size.y) {
      this._acc?.dispose();
      this._acc = new THREE.WebGLRenderTarget(size.x, size.y, { samples: 4, depthBuffer: true });
    }
    const autoClear = renderer.autoClear, bg = scene.background;
    renderer.setRenderTarget(this._acc);
    if (changed) {
      const cc = renderer.getClearColor(new THREE.Color()), ca = renderer.getClearAlpha();
      if (bg?.isColor) renderer.setClearColor(bg, 1);
      renderer.clear();
      renderer.setClearColor(cc, ca);
    }
    renderer.autoClear = false;
    scene.background = null;
    // other objects of the scene are drawn once per view
    const others = scene.children.filter((o) => o !== this.group && o.visible && !o.isLight);
    if (!changed) others.forEach((o) => (o.visible = false));
    const T = this._timer, q = T.ext && !T.pending.length && tris > this.budget * 0.5 ? T.gl.createQuery() : null;
    if (q) T.gl.beginQuery(T.ext.TIME_ELAPSED_EXT, q);
    renderer.render(scene, camera);
    if (this._ghost.on) {
      // the rest, grey and see-through, over what the selection left in the depth buffer
      others.forEach((o) => (o.visible = false));
      const swapped = [];
      for (const d of this.group.children) {
        const g = d.visible && this._ghostOf.get(d.material);
        if (g) {
          swapped.push([d, d.material, d.renderOrder]);
          d.material = g;
          d.renderOrder = 2;
        }
      }
      renderer.render(scene, camera);
      for (const [d, m, r] of swapped) {
        d.material = m;
        d.renderOrder = r;
      }
    }
    if (q) {
      T.gl.endQuery(T.ext.TIME_ELAPSED_EXT);
      T.pending.push({ q, tris });
    }
    others.forEach((o) => (o.visible = true));
    scene.background = bg;
    renderer.autoClear = autoClear;
    renderer.setRenderTarget(null);
    this._blit(renderer);
    // uploads are the frame's main CPU cost: keep it near 8 ms
    if (upload) {
      const cpu = performance.now() - now;
      if (cpu > 12) this.uploadBudget = Math.max(2 * MB, this.uploadBudget * 0.7);
      else if (cpu < 6) this.uploadBudget = Math.min(64 * MB, this.uploadBudget * 1.2);
    }
    this._evictOld();
    return this._cursor >= this._plan.length;
  }

  /**
   * Compile every shader this scene uses ahead, in the background (parallel
   * compilation where the browser has it): the first tile, the first click and
   * the first hidden type then never wait for a compiler.
   */
  _warm(renderer, scene, camera) {
    const THREE = this.THREE;
    this._warmed = true;
    const g = new THREE.BufferGeometry();
    g.setAttribute("position", new THREE.BufferAttribute(new Float32Array(9), 3));
    g.setAttribute("color", new THREE.BufferAttribute(new Uint8Array(12), 4, true));
    g.setIndex([0, 1, 2]);
    const inst = (m) => {
      const x = new THREE.InstancedMesh(g, m, 1);
      x.setColorAt(0, new THREE.Color());
      return x;
    };
    this._uploadMat ??= new THREE.MeshBasicMaterial({ colorWrite: false, depthWrite: false, depthTest: false });
    const group = new THREE.Group();
    group.add(
      new THREE.Mesh(g, this.materials[0]), new THREE.Mesh(g, this.materials[1]),
      inst(this.materials[2]), inst(this.materials[3]),
      new THREE.Mesh(g, this._pickMaterial(false, 0)), inst(this._pickMaterial(false, 0)),
      new THREE.Mesh(g, this._uploadMat),
    );
    group.traverse((o) => (o.frustumCulled = false));
    this._blitQuad();
    // a shader depends on where it draws: the model is drawn into render
    // targets (linear colour), the finished picture onto the canvas
    const rt = new THREE.WebGLRenderTarget(1, 1), target = renderer.getRenderTarget();
    const compile = (what, into) => {
      renderer.setRenderTarget(into);
      const p = renderer.compileAsync?.(what, camera, scene) ?? Promise.resolve(renderer.compile(what, camera, scene));
      renderer.setRenderTarget(target);
      return p;
    };
    const done = () => {
      g.dispose();
      rt.dispose();
    };
    Promise.all([compile(group, rt), compile(this._quad, null)]).then(done, done);
  }

  /**
   * Compile the shaders of tiled scenes on `renderer` now, before any model:
   * call once at start-up so the first tiles show without waiting for the GPU
   * to compile them (a second or more on some systems). Shaders are shared by
   * every scene drawn on that renderer.
   */
  static warm(THREE, renderer, scene, camera) {
    // its materials are not disposed: that would delete the programs again
    new IfcTileScene(THREE)._warm(renderer, scene, camera);
  }

  /**
   * Triangles per frame: as many as the GPU draws in `frameMs` (10 ms), from
   * GPU timer queries where the browser has them; else from the time between
   * frames (missed frames lower it, quick ones raise it).
   */
  _adapt(renderer, now) {
    const T = (this._timer ??= (() => {
      const gl = renderer.getContext();
      return { gl, ext: gl.getExtension("EXT_disjoint_timer_query_webgl2"), pending: [] };
    })());
    const clamp = (b) => Math.min(5e8, Math.max(2e5, b));
    if (T.ext) {
      const job = T.pending[0];
      if (job && T.gl.getQueryParameter(job.q, T.gl.QUERY_RESULT_AVAILABLE)) {
        T.pending.shift();
        const ms = T.gl.getQueryParameter(job.q, T.gl.QUERY_RESULT) / 1e6;
        T.gl.deleteQuery(job.q);
        if (!T.gl.getParameter(T.ext.GPU_DISJOINT_EXT) && ms > 0.5) {
          // a third of the way to the rate measured, never more than doubling
          const want = clamp((job.tris / ms) * this.frameMs);
          this.budget = clamp(Math.min(this.budget * 2, this.budget + (want - this.budget) / 3));
        }
      }
    } else if (this._last && this._drewFull) {
      const dt = now - this._last;
      // a long gap is the tab in the background, not the GPU
      if (dt < 100) {
        if (dt > 24) this.budget = clamp(this.budget * 0.8);
        else if (dt < 19) this.budget = clamp(this.budget * 1.1);
      }
    }
    this._last = now;
    this._drewFull = false;
  }

  _blit(renderer) {
    this._blitQuad();
    this._quad.material.uniforms.map.value = this._acc.texture;
    const autoClear = renderer.autoClear;
    renderer.autoClear = false;
    renderer.render(this._quad, this._quadCam);
    renderer.autoClear = autoClear;
  }

  _blitQuad() {
    const THREE = this.THREE;
    if (!this._quad) {
      const m = new THREE.ShaderMaterial({
        uniforms: { map: { value: null } }, depthTest: false, depthWrite: false,
        vertexShader: "varying vec2 uv0; void main() { uv0 = uv; gl_Position = vec4(position.xy, 0.0, 1.0); }",
        fragmentShader: "uniform sampler2D map; varying vec2 uv0; void main() { gl_FragColor = texture2D(map, uv0); }",
      });
      this._quad = new THREE.Mesh(new THREE.PlaneGeometry(2, 2), m);
      this._quad.frustumCulled = false;
      this._quadCam = new THREE.OrthographicCamera(-1, 1, 1, -1, 0, 1);
    }
  }

  /** Over the memory budget: drop the tiles unused the longest. */
  _evictOld() {
    if (!this.reloadable || this.bytes <= this.memory) return;
    // never a tile in view: only those out of it, unused the longest first
    const old = this.tiles.filter((t) => t?.state === "ready" && !this._seenSet?.has(t)).sort((a, b) => a.used - b.used);
    for (const t of old) {
      if (this.bytes <= this.memory * 0.9) break;
      this._evict(t);
    }
  }

  // ------------------------------------------------------------ picking

  /** The product at canvas position (`x`, `y`, CSS pixels), from a one-pixel id pass on the GPU. */
  pickAt(renderer, camera, x, y) {
    return this.hitAt(renderer, camera, x, y)?.product ?? null;
  }

  /**
   * What is at canvas position (`x`, `y`, CSS pixels): `{product, point}`,
   * the product (as `pickAt` gives it) and the world point of its surface
   * there, or null over the background. From the same one-pixel pass as
   * `pickAt`; a viewer zooms toward `point` to never pass through what it
   * zooms to.
   */
  hitAt(renderer, camera, x, y) {
    const THREE = this.THREE;
    this._pickRT ??= new THREE.WebGLRenderTarget(1, 1, { type: THREE.FloatType, depthBuffer: true });
    const canvas = renderer.domElement.getBoundingClientRect();
    // only the tiles the ray under the mouse goes through
    this._ray ??= new THREE.Raycaster();
    // through the centre of the pixel drawn below, where its depth is
    x = Math.floor(x) + 0.5;
    y = Math.floor(y) + 0.5;
    this._ray.setFromCamera(new THREE.Vector2((x / canvas.width) * 2 - 1, 1 - (y / canvas.height) * 2), camera);
    const list = [], hit = new THREE.Vector3();
    for (const t of this.tiles) {
      if (t?.state !== "ready" || t.off || (t.box && !this._ray.ray.intersectBox(t.box, hit))) continue;
      for (const d of t.drawables) list.push(d);
    }
    if (!list.length) return null;
    const v = camera.view?.enabled ? { ...camera.view } : null;
    const [fw, fh, ox, oy] = v ? [v.fullWidth, v.fullHeight, v.offsetX, v.offsetY] : [canvas.width, canvas.height, 0, 0];
    camera.setViewOffset(fw, fh, ox + x - 0.5, oy + y - 0.5, 1, 1);
    const others = this.group.children.filter((o) => o.visible);
    for (const o of others) o.visible = false;
    const materials = list.map((d, k) => {
      const saved = d.mesh.material;
      d.mesh.material = this._pickMaterial(d.transparent, k + 1);
      d.mesh.visible = true;
      return saved;
    });
    const out = new Float32Array(4), cc = renderer.getClearColor(new THREE.Color()), ca = renderer.getClearAlpha();
    renderer.setRenderTarget(this._pickRT);
    renderer.setClearColor(0x000000, 0);
    renderer.clear();
    renderer.render(this.group, camera);
    renderer.readRenderTargetPixels(this._pickRT, 0, 0, 1, 1, out);
    renderer.setRenderTarget(null);
    renderer.setClearColor(cc, ca);
    list.forEach((d, k) => {
      d.mesh.material = materials[k];
      d.mesh.visible = false;
    });
    for (const o of others) o.visible = true;
    if (v) camera.setViewOffset(v.fullWidth, v.fullHeight, v.offsetX, v.offsetY, v.width, v.height);
    else camera.clearViewOffset();
    const d = list[Math.round(out[0]) - 1];
    if (!d) return null;
    // the view depth drawn there, along the ray under the mouse
    const dir = this._ray.ray.direction, ahead = camera.getWorldDirection(new THREE.Vector3());
    const point = this._ray.ray.origin.clone().addScaledVector(dir, out[2] / Math.max(dir.dot(ahead), 1e-6));
    const id = Math.round(out[1]);
    if (d.instanced) return { product: this._handle(d.tile, d.rows[id]), point };
    // the row whose vertices hold `id`
    let lo = 0, hi = d.vstarts.length - 1;
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1;
      if (d.vstarts[mid] <= id) lo = mid; else hi = mid - 1;
    }
    return { product: this._handle(d.tile, d.rows[lo]), point };
  }

  _pickMaterial(transparent, k) {
    const THREE = this.THREE;
    this._pickBase ??= new THREE.ShaderMaterial({
      side: THREE.DoubleSide,
      clipping: true, // a section cut away is not picked
      uniforms: { objectId: { value: 0 } },
      vertexShader: `
        flat varying int vId;
        varying float vDepth;
        #include <common>
        #include <logdepthbuf_pars_vertex>
        #include <clipping_planes_pars_vertex>
        void main() {
          #include <begin_vertex>
          #include <project_vertex>
          #include <logdepthbuf_vertex>
          #include <clipping_planes_vertex>
          vDepth = -mvPosition.z;
          #ifdef USE_INSTANCING
            vId = gl_InstanceID;
          #else
            vId = gl_VertexID;
          #endif
        }`,
      fragmentShader: `
        uniform float objectId;
        flat varying int vId;
        varying float vDepth;
        #include <logdepthbuf_pars_fragment>
        #include <clipping_planes_pars_fragment>
        void main() {
          #include <clipping_planes_fragment>
          #include <logdepthbuf_fragment>
          gl_FragColor = vec4(objectId, float(vId), vDepth, 1.0);
        }`,
    });
    this._pickMats ??= [];
    const m = (this._pickMats[k] ??= this._pickBase.clone());
    m.uniforms.objectId.value = k;
    return m;
  }

  _handle(t, row) {
    const p = t?.products ?? t?.index;
    if (!p || row == null || row >= p.count) return null;
    return { id: p.ids[row], type: p.typeNames[p.type[row]], tile: t.i, row };
  }

  // ------------------------------------------------------------ appearance

  /** Paint a product in `rgba` (0-255 x4), or back in its own colours with `null`. */
  highlight(handles, rgba = null) {
    for (const h of [].concat(handles ?? [])) {
      const t = h && this.tiles[h.tile];
      if (!t) continue;
      if (rgba) t.paint.set(h.row, rgba);
      else t.paint.delete(h.row);
      if (t.state !== "ready") continue;
      this._eachInstance(t, h.row, (d, n) => this._instanceState(t, d, n));
      if (this._merged(t, h.row)) this._rebuild.add(t);
    }
    this._rebuildSome();
    this.dirty = true;
  }

  /**
   * Ghost the model around a selection: products painted in `rgba` (the
   * selection colour given to `highlight`) are drawn as they are, every other
   * one faded (see-through, in its own colours), so the selection stands out
   * even behind walls. `on: false` draws everything normally. `opacity`
   * (default 0.25) is how much of the rest shows; `tint` (0..1, default 0)
   * mixes `color` ([r, g, b] 0-255) into it, 1 for plain grey.
   */
  setGhost(on, rgba = null, { color, tint, opacity } = {}) {
    const g = this._ghost, u = g.uniforms;
    g.on = !!on && !!rgba;
    u.uGhostOn.value = g.on ? 1 : 0;
    if (rgba) u.uGhostSel.value.set(rgba[0] / 255, rgba[1] / 255, rgba[2] / 255);
    if (color) u.uGhostColor.value.setRGB(color[0] / 255, color[1] / 255, color[2] / 255);
    if (tint != null) u.uGhostTint.value = tint;
    if (opacity != null) u.uGhostAlpha.value = opacity;
    this.dirty = true;
  }

  // the shader part of ghosting: a fragment is "selected" when its colour is the selection's
  _ghostable(m) {
    const u = this._ghost.uniforms;
    m.customProgramCacheKey = () => (m.defines?.IFC_GHOST !== undefined ? "ifc-ghost" : "ifc-ghostable");
    m.onBeforeCompile = (shader) => {
      Object.assign(shader.uniforms, u);
      shader.fragmentShader = "uniform vec3 uGhostSel;\nuniform float uGhostOn;\nuniform vec3 uGhostColor;\nuniform float uGhostTint;\nuniform float uGhostAlpha;\n" +
        shader.fragmentShader.replace("#include <color_fragment>", `#include <color_fragment>
#if defined( USE_COLOR ) || defined( USE_COLOR_ALPHA ) || defined( USE_INSTANCING_COLOR )
  bool ifcSel = all( lessThan( abs( vColor.rgb - uGhostSel ), vec3( 0.006 ) ) );
#else
  bool ifcSel = false;
#endif
#ifdef IFC_GHOST
  if ( ifcSel ) discard;
  diffuseColor.rgb = mix( diffuseColor.rgb, uGhostColor, uGhostTint );
  diffuseColor.a = min( diffuseColor.a, uGhostAlpha );
#else
  if ( uGhostOn > 0.5 && !ifcSel ) discard;
#endif`);
    };
  }

  /** Show or hide every product of a type (upper case), loaded or not. */
  setTypeVisible(type, visible) {
    if (visible) this.hiddenTypes.delete(type);
    else this.hiddenTypes.add(type);
    // each tile with the type is updated in its turn, those in view first: the
    // call itself takes no time whatever the model's size
    for (const t of this.tiles) if (t?.meta?.types?.[type] || t?.products?.typeNames.includes(type)) t.typesStale = true;
    for (const t of this.tiles) if (t?.typesStale && t.state === "ready") this._rebuild.add(t);
    this._rebuildSome();
    this.dirty = true;
  }

  /** Show or hide products (handles from `pickAt`), loaded or not. */
  setVisible(handles, visible) {
    for (const h of [].concat(handles ?? [])) {
      if (!h) continue;
      const rows = this.hiddenRows.get(h.tile) ?? this.hiddenRows.set(h.tile, new Set()).get(h.tile);
      if (visible) rows.delete(h.row);
      else rows.add(h.row);
      if (!rows.size) this.hiddenRows.delete(h.tile);
      this._stale(this.tiles[h.tile]);
    }
    this._rebuildSome();
    this.dirty = true;
  }

  /** Show only these products (handles); an empty list or null shows every product again. */
  isolate(handles) {
    const list = [].concat(handles ?? []).filter(Boolean);
    this.isolated = list.length ? new Map() : null;
    for (const h of list) (this.isolated.get(h.tile) ?? this.isolated.set(h.tile, new Set()).get(h.tile)).add(h.row);
    for (const t of this.tiles) this._stale(t);
    this._rebuildSome();
    this.dirty = true;
  }

  /**
   * Show or hide products by STEP id, in tiles loaded or not (a tile applies
   * it when it arrives): what a spatial tree, with no handles, uses.
   */
  setVisibleIds(ids, visible) {
    for (const id of ids ?? []) visible ? this.hiddenIds.delete(id) : this.hiddenIds.add(id);
    for (const t of this.tiles) this._stale(t);
    this._rebuildSome();
    this.dirty = true;
  }

  /** Show only the products with these STEP ids (loaded or not); null or [] shows every product again. */
  isolateIds(ids) {
    const list = [...(ids ?? [])];
    this.isolatedIds = list.length ? new Set(list) : null;
    for (const t of this.tiles) this._stale(t);
    this._rebuildSome();
    this.dirty = true;
  }

  /** Handles of the products with these STEP ids, among the tiles loaded so far. */
  handlesOf(ids) {
    const want = ids instanceof Set ? ids : new Set(ids ?? []), out = [];
    if (!want.size) return out;
    for (const t of this.tiles) {
      const p = t?.products ?? t?.index; // dropped tiles too
      if (!p) continue;
      for (let r = 0; r < p.count; r++) if (want.has(p.ids[r])) out.push(this._handle(t, r));
    }
    return out;
  }

  /** The union of the boxes of the tiles that hold these handles (a coarse box of the products). */
  tilesBox(handles) {
    const box = new this.THREE.Box3();
    for (const h of [].concat(handles ?? [])) {
      const b = h && this.tiles[h.tile]?.box;
      if (b) box.union(b);
    }
    return box;
  }

  /** Show every product: no hidden type, no hidden product, nothing isolated. */
  showAll() {
    this.hiddenTypes.clear();
    this.hiddenRows.clear();
    this.hiddenIds.clear();
    this.isolated = null;
    this.isolatedIds = null;
    for (const t of this.tiles) this._stale(t);
    this._rebuildSome();
    this.dirty = true;
  }

  /** Whether a product (handle) is hidden, by its type, by itself or by an isolation. */
  isHidden(h) {
    const t = h && this.tiles[h.tile];
    if (!t?.products) return !!this.hiddenRows.get(h?.tile)?.has(h?.row);
    return this._hides(t)(h.row);
  }

  /**
   * How far loading and drawing are: `tiles` known and `ready` (on the GPU),
   * `inView` and `readyInView` (those the camera sees), `loading` (being read),
   * `drawn` (0..1, the share of the current picture drawn so far).
   */
  progress() {
    let tiles = 0, ready = 0, inView = 0, readyInView = 0;
    for (const t of this.tiles) {
      if (!t) continue;
      tiles++;
      if (t.state === "ready") ready++;
    }
    for (const t of this._seen ?? []) {
      inView++;
      if (t.state === "ready") readyInView++;
    }
    return { tiles, ready, inView, readyInView, loading: this.loading, drawn: this._plan.length ? this._cursor / this._plan.length : 1 };
  }

  /** A tile's hidden products to be worked out again (at once when it is on the GPU). */
  _stale(t) {
    if (!t) return;
    t.typesStale = true;
    if (t.state === "ready") this._rebuild.add(t);
  }

  /** Whether row `r` of tile `t` is hidden, as a function (the tile's products must be known). */
  _hides(t) {
    const p = t.products, types = p.typeNames.map((n) => this.hiddenTypes.has(n));
    const rows = this.hiddenRows.get(t.i), iso = this.isolated, mine = iso?.get(t.i);
    const ids = this.hiddenIds.size ? this.hiddenIds : null, only = this.isolatedIds;
    return (r) => types[p.type[r]] || !!rows?.has(r) || (!!iso && !mine?.has(r)) ||
      (!!ids && ids.has(p.ids[r])) || (!!only && !only.has(p.ids[r]));
  }

  /** The colour (0-255 x3) a type is drawn in, once a tile with it was loaded; else null. */
  typeColor(type) {
    return this.typeColors.get(type) ?? null;
  }

  _typeColors(chunk) {
    const p = chunk.products, it = chunk.instances;
    for (let r = 0; r < p.count; r++) {
      const type = p.typeNames[p.type[r]];
      if (this.typeColors.has(type)) continue;
      for (let b = 0; b < 2; b++) {
        const at = r * 8 + b * 4;
        if (!p.ranges[at + 3]) continue;
        const c = chunk.batches[b].colors, v = p.ranges[at];
        this.typeColors.set(type, [c[v * 4], c[v * 4 + 1], c[v * 4 + 2]]);
        break;
      }
      const [first, n] = [p.instances[r * 2], p.instances[r * 2 + 1]];
      if (!this.typeColors.has(type) && n) this.typeColors.set(type, [...it.colors.subarray(first * 4, first * 4 + 3)]);
    }
  }

  /**
   * A tile's hidden products again (types, products, isolation); its instances
   * updated. Whether any product with merged geometry changed.
   */
  _hiddenFromTypes(t) {
    t.typesStale = false;
    const p = t.products, hide = this._hides(t);
    let merged = false;
    for (let r = 0; r < p.count; r++) {
      const h = hide(r);
      if (h === t.hidden.has(r)) continue;
      if (h) t.hidden.add(r);
      else t.hidden.delete(r);
      merged ||= this._merged(t, r);
    }
    this._syncInstances(t);
    this.dirty = true;
    return merged;
  }

  /** Whether row `r` has merged (not instanced) geometry. */
  _merged(t, r) {
    return !!(t.products.ranges[r * 8 + 3] || t.products.ranges[r * 8 + 7]);
  }

  /** Hidden products out of a batch's indices, painted ones into its colours (in place). */
  _bake(t, bi, { colors, indices }) {
    const p = t.products;
    for (const r of t.hidden) {
      const at = r * 8 + bi * 4, t0 = p.ranges[at + 2], tn = p.ranges[at + 3];
      if (tn) indices.fill(0, t0 * 3, (t0 + tn) * 3);
    }
    for (const [r, rgba] of t.paint) {
      const at = r * 8 + bi * 4, v0 = p.ranges[at], vn = p.ranges[at + 1];
      if (!p.ranges[at + 3]) continue;
      for (let v = v0; v < v0 + vn; v++) colors.set(rgba, v * 4);
    }
  }

  /**
   * Tiles whose hidden or painted products changed: their merged geometry is
   * read again (it is not kept in JavaScript), baked and sent to the GPU, the
   * tiles in view first, two at a time; frames go on meanwhile.
   */
  _rebuildSome() {
    const start = performance.now();
    while (this._rebuilding < 3 && this._rebuild.size) {
      // a few milliseconds at a time: the rest after the next frame
      if (performance.now() - start > 4) {
        this._rebuildLater ??= setTimeout(() => {
          this._rebuildLater = null;
          this._rebuildSome();
        });
        return;
      }
      const t = (this._seen ?? []).find((x) => this._rebuild.has(x)) ?? this._rebuild.values().next().value;
      this._rebuild.delete(t);
      if (t.state !== "ready") continue;
      if (t.typesStale && !this._hiddenFromTypes(t)) continue; // only instances changed
      this._rebuilding++;
      const src = t.keep ? Promise.resolve(t.keep.map((b) => ({ colors: b.colors.slice(), indices: b.indices.slice() }))) : this.load?.(t.i).then((c) => c.batches);
      Promise.resolve(src)
        .then((batches) => {
          if (!batches || t.state !== "ready") return;
          for (const d of t.drawables) {
            if (d.instanced) continue;
            const b = batches[d.batch], g = d.mesh.geometry;
            this._bake(t, d.batch, b);
            g.index.array = b.indices;
            g.index.needsUpdate = true;
            g.attributes.color.array = b.colors;
            g.attributes.color.needsUpdate = true;
            this._upload(d.mesh);
          }
          this.dirty = true;
        })
        .catch((e) => this.disposed || console.warn(`tile ${t.i}:`, e))
        .finally(() => {
          this._rebuilding--;
          this._rebuildSome();
        });
    }
  }

  /**
   * Send a mesh's changed buffers to the GPU now (one triangle drawn into a
   * 1x1 target), so their arrays are dropped at once and not when the mesh is
   * next in view.
   */
  _upload(mesh) {
    const renderer = this._renderer, THREE = this.THREE;
    if (!renderer) return;
    this._pickRT ??= new THREE.WebGLRenderTarget(1, 1, { type: THREE.FloatType, depthBuffer: true });
    this._uploadMat ??= new THREE.MeshBasicMaterial({ colorWrite: false, depthWrite: false, depthTest: false });
    this._uploadCam ??= new THREE.OrthographicCamera();
    const { material, visible, frustumCulled } = mesh, range = mesh.geometry.drawRange.count, target = renderer.getRenderTarget();
    Object.assign(mesh, { material: this._uploadMat, visible: true, frustumCulled: false });
    mesh.geometry.setDrawRange(0, 3);
    renderer.setRenderTarget(this._pickRT);
    renderer.render(mesh, this._uploadCam);
    renderer.setRenderTarget(target);
    mesh.geometry.setDrawRange(0, range);
    Object.assign(mesh, { material, visible, frustumCulled });
  }

  /** Instances' hidden and painted state (their arrays are small and kept). */
  _syncInstances(t) {
    for (const d of t.drawables) if (d.instanced) d.rows.forEach((r, n) => this._instanceState(t, d, n));
  }

  _instanceState(t, d, n) {
    const r = d.rows[n], m = d.mesh.instanceMatrix, col = d.mesh.instanceColor;
    d.fullMat ??= new Map();
    d.origColor ??= new Map();
    if (t.hidden.has(r)) {
      if (!d.fullMat.has(n)) d.fullMat.set(n, m.array.slice(n * 16, n * 16 + 16));
      m.array.fill(0, n * 16, n * 16 + 16);
      m.needsUpdate = true;
    } else if (d.fullMat.has(n)) {
      m.array.set(d.fullMat.get(n), n * 16);
      d.fullMat.delete(n);
      m.needsUpdate = true;
    }
    const rgba = t.paint.get(r);
    if (rgba) {
      if (!d.origColor.has(n)) d.origColor.set(n, col.array.slice(n * 3, n * 3 + 3));
      col.array.set([rgba[0] / 255, rgba[1] / 255, rgba[2] / 255], n * 3);
      col.needsUpdate = true;
    } else if (d.origColor.has(n)) {
      col.array.set(d.origColor.get(n), n * 3);
      d.origColor.delete(n);
      col.needsUpdate = true;
    }
  }

  _eachInstance(t, r, f) {
    const p = t.products, [first, n] = [p.instances[r * 2], p.instances[r * 2 + 1]];
    for (let k = first; k < first + n; k++) f(t.drawables[t.instRef[k * 2]], t.instRef[k * 2 + 1]);
  }

  /** World box of every tile known (loaded or not), but those turned off. */
  box() {
    const box = new this.THREE.Box3();
    for (const t of this.tiles) if (t?.box && !t.off) box.union(t.box);
    return box;
  }

  /** The box of tiles `from` .. `to - 1` (one model of several, say), turned off or not. */
  boxOfTiles(from, to) {
    const box = new this.THREE.Box3();
    for (let i = from; i < Math.min(to, this.tiles.length); i++) if (this.tiles[i]?.box) box.union(this.tiles[i].box);
    return box;
  }

  /**
   * Turn tiles `from` .. `to - 1` off (`off` true: not drawn, picked, loaded
   * or framed) or on again: a whole model of several shown or hidden.
   */
  setTilesOff(from, to, off) {
    for (let i = from; i < Math.min(to, this.tiles.length); i++) if (this.tiles[i]) this.tiles[i].off = !!off;
    this.dirty = true;
  }

  /**
   * Remove tiles `from` .. `to - 1` and the shared geometries they define
   * (their GPU memory goes at once); their indices are not used again.
   */
  removeTiles(from, to) {
    for (let i = from; i < Math.min(to, this.tiles.length); i++) {
      const t = this.tiles[i];
      if (!t) continue;
      if (t.state === "ready") this._evict(t);
      this._rebuild.delete(t);
      this.hiddenRows.delete(i);
      this.isolated?.delete(i);
      this.tiles[i] = null;
    }
    for (const [k, i] of this.geomTile) {
      if (i < from || i >= to) continue;
      this.geometries.get(k)?.dispose();
      this.geometries.delete(k);
      this.geomTile.delete(k);
    }
    this._seen = this._seen?.filter((t) => t && this.tiles[t.i] === t);
    this._seenSet = new Set(this._seen ?? []);
    this.dirty = true;
  }

  dispose() {
    this.disposed = true;
    for (const job of this._timer?.pending ?? []) this._timer.gl.deleteQuery(job.q);
    for (const t of this.tiles) if (t?.state === "ready") this._evict(t);
    for (const g of this.geometries.values()) g.dispose();
    for (const m of this.materials) m.dispose();
    for (const m of this.ghostMaterials ?? []) m.dispose();
    this._uploadMat?.dispose();
    this._quad?.material.dispose();
    this._quad?.geometry.dispose();
    this._acc?.dispose();
    this._pickRT?.dispose();
    this._rectRT?.dispose();
    this._pickBase?.dispose();
    for (const m of this._pickMats ?? []) m?.dispose();
    this.tiles = [];
    this.group.removeFromParent();
  }
}

/** Attribute data stays on the GPU only. */
function dropArray() {
  this.array = null;
}

/**
 * Fit `camera`'s near and far planes to `box` (a scene's `box()`) for where
 * the camera is now: call every frame, before rendering. Far ends just past
 * the box's farthest corner; near is as far out as nothing in the box can be
 * nearer, and only small when the camera is among the objects. Planes fixed
 * once for the whole model cut objects open when zooming in close (the near
 * plane passes through them) and lose them when zooming far out. `renderer`
 * tells how small near may get: much smaller with a logarithmic depth buffer.
 * Returns whether the planes changed (the projection was updated then).
 */
export function fitClipPlanes(camera, box, renderer = null) {
  if (!box || box.isEmpty?.() || !camera.isPerspectiveCamera) return false;
  camera.updateMatrixWorld();
  const e = camera.matrixWorld.elements, eye = [e[12], e[13], e[14]];
  const lo = [box.min.x, box.min.y, box.min.z], hi = [box.max.x, box.max.y, box.max.z];
  let far2 = 0, near2 = 0;
  for (let k = 0; k < 3; k++) {
    far2 += Math.max(Math.abs(eye[k] - lo[k]), Math.abs(eye[k] - hi[k])) ** 2;
    near2 += Math.max(lo[k] - eye[k], 0, eye[k] - hi[k]) ** 2; // 0 inside the box
  }
  // a logarithmic depth buffer keeps its precision whatever the ratio
  const ratio = renderer?.capabilities?.logarithmicDepthBuffer ? 1e-6 : 1e-4;
  const far = Math.max(Math.sqrt(far2) * 1.05, 1e-3);
  const near = Math.max(Math.sqrt(near2) * 0.9, far * ratio);
  // a tiny relative change is not worth a new projection (and a new frame)
  if (Math.abs(camera.near - near) <= near * 1e-3 && Math.abs(camera.far - far) <= far * 1e-3) return false;
  camera.near = near;
  camera.far = far;
  camera.updateProjectionMatrix();
  return true;
}
