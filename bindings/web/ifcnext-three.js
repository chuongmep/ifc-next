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
//   the tiles in view are asked for (`onNeed`), nearest and most important first.
// * Rendering keeps a time budget. A frame draws as many triangles as the GPU
//   managed in the last frames' 16 ms, important tiles first, into an
//   accumulation buffer; while the camera rests, the next frames add the rest
//   on top until the picture is complete, then drawing stops altogether.
// * Memory has a budget: tiles out of view the longest are dropped from the
//   GPU (`onNeed` brings them back), and positions are not kept in JavaScript
//   once uploaded.
// * Picking reads one pixel of an id pass on the GPU, at any model size.
//
//   const view = new IfcTileScene(THREE, { onNeed: (i) => engine.tile(i).then((c) => view.addTile(i, c)) });
//   scene.add(view.group);
//   view.setManifest(manifest);                         // from IfcEngine.open's onManifest
//   renderer.setAnimationLoop(() => view.render(renderer, scene, camera));
//   const p = view.pickAt(renderer, camera, x, y);      // {id, type, tile, row} or null

const MB = 1 << 20;

export class IfcTileScene {
  /**
   * `onNeed(i)`: load tile `i` (call `addTile` with it); a promise. `memory`:
   * bytes of geometry to keep (default 1.5 GB). `reloadable`: tiles can be
   * loaded again, so they may be dropped (default true).
   */
  constructor(THREE, { side = THREE.DoubleSide, onNeed = null, memory = 1536 * MB, reloadable = true, loads = 4 } = {}) {
    this.THREE = THREE;
    this.onNeed = onNeed;
    this.memory = memory;
    this._hideQueue = new Set();
    this.reloadable = reloadable;
    this.maxLoads = loads;
    this.group = new THREE.Group();
    this.group.name = "ifc";
    this.tiles = [];
    this.geometries = new Map(); // shared geometry key -> BufferGeometry
    this.geomTile = new Map(); // shared geometry key -> tile that defines it
    this.hiddenTypes = new Set();
    this.bytes = 0;
    this.loading = 0;
    this.frame = 0;
    // triangles per frame, adapted to what the GPU draws in a frame
    this.budget = 3e6;
    this.uploadBudget = 48 * MB;
    this.dirty = true;
    const material = (transparent, vertexColors) => new THREE.MeshLambertMaterial({
      vertexColors, flatShading: true, side, transparent, depthWrite: !transparent,
      polygonOffset: true, polygonOffsetFactor: 1, polygonOffsetUnits: 1,
    });
    this.materials = [material(false, true), material(true, true), material(false, false), material(true, false)];
    this.materials[3].opacity = 0.5;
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
    const THREE = this.THREE, t = this._tile(i, meta);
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
    const p = chunk.products;
    t.products = p;
    t.drawables = [];
    t.bytes = 0;
    chunk.batches.forEach((b, bi) => {
      if (!b.indices.length) return;
      const g = new THREE.BufferGeometry();
      g.setAttribute("position", new THREE.BufferAttribute(b.positions, 3, !!b.quant).onUpload(dropArray));
      g.setAttribute("color", new THREE.BufferAttribute(b.colors, 4, true));
      g.setIndex(new THREE.BufferAttribute(b.indices, 1));
      const mesh = new THREE.Mesh(g, this.materials[bi]);
      if (b.quant) {
        mesh.position.fromArray(b.quant.center);
        mesh.scale.fromArray(b.quant.half);
      }
      mesh.matrixAutoUpdate = false;
      mesh.updateMatrix();
      mesh.updateMatrixWorld();
      g.computeBoundingSphere();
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
      const [key, tr] = id.split("|"), geo = this.geometries.get(Number(key)), transparent = tr === "1";
      const mesh = new THREE.InstancedMesh(geo, this.materials[transparent ? 3 : 2], list.length);
      const rows = new Uint32Array(list.length), qu = geo.userData.quant;
      list.forEach((k, n) => {
        m.fromArray(it.matrices, k * 16);
        if (qu) m.multiply(q.makeScale(...qu.half).setPosition(...qu.center));
        mesh.setMatrixAt(n, m);
        mesh.setColorAt(n, c.setRGB(it.colors[k * 4] / 255, it.colors[k * 4 + 1] / 255, it.colors[k * 4 + 2] / 255));
        rows[n] = it.products[k];
      });
      mesh.computeBoundingSphere();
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
    // hidden types and the product's own state
    if (this.hiddenTypes.size) {
      for (let r = 0; r < p.count; r++) if (this.hiddenTypes.has(p.typeNames[p.type[r]])) t.hidden.add(r);
    }
    if (t.hidden.size) this._syncHidden(t);
    for (const [r, rgba] of t.paint) this._applyPaint(t, r, rgba);
    this.dirty = true;
    // tiles that waited for a geometry of this one
    for (const w of this.tiles) if (w?.state === "waiting" && w.chunk) this.addTile(w.i, w.chunk);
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
    if (!this.onNeed || t.state === "loading" || t.state === "ready" || t.state === "waiting") return;
    t.state = "loading";
    this.loading++;
    Promise.resolve(this.onNeed(t.i))
      .catch((e) => {
        console.warn(`tile ${t.i}:`, e);
        t.state = "failed";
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
    if (!this.onNeed) return;
    const want = (t) => t && (t.state === "none" || t.state === "evicted");
    for (const t of this._seen ?? []) {
      if (this.loading >= this.maxLoads) return;
      if (want(t)) this._request(t);
    }
    if (this.bytes > this.memory * 0.8 || !this._eye) return;
    const rest = this.tiles.filter((t) => want(t) && !this._seenSet?.has(t) && t.box);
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
      if (!t) continue;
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
    this._syncSome(now);
    const changed = this._viewChanged(renderer, camera);
    // adapt the budget to the time the last full-budget frames took
    if (this._last && this._drewFull) {
      const dt = now - this._last;
      if (dt > 24) this.budget = Math.max(2e5, this.budget * 0.8);
      else if (dt < 19) this.budget = Math.min(5e8, this.budget * 1.1);
    }
    this._last = now;
    this._drewFull = false;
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
    renderer.render(scene, camera);
    others.forEach((o) => (o.visible = true));
    scene.background = bg;
    renderer.autoClear = autoClear;
    renderer.setRenderTarget(null);
    this._blit(renderer);
    this._evictOld();
    return this._cursor >= this._plan.length;
  }

  _blit(renderer) {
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
    this._quad.material.uniforms.map.value = this._acc.texture;
    const autoClear = renderer.autoClear;
    renderer.autoClear = false;
    renderer.render(this._quad, this._quadCam);
    renderer.autoClear = autoClear;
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
    const THREE = this.THREE;
    this._pickRT ??= new THREE.WebGLRenderTarget(1, 1, { type: THREE.FloatType, depthBuffer: true });
    const canvas = renderer.domElement.getBoundingClientRect();
    // only the tiles the ray under the mouse goes through
    this._ray ??= new THREE.Raycaster();
    this._ray.setFromCamera(new THREE.Vector2((x / canvas.width) * 2 - 1, 1 - (y / canvas.height) * 2), camera);
    const list = [], hit = new THREE.Vector3();
    for (const t of this.tiles) {
      if (t?.state !== "ready" || (t.box && !this._ray.ray.intersectBox(t.box, hit))) continue;
      for (const d of t.drawables) list.push(d);
    }
    if (!list.length) return null;
    const v = camera.view?.enabled ? { ...camera.view } : null;
    const [fw, fh, ox, oy] = v ? [v.fullWidth, v.fullHeight, v.offsetX, v.offsetY] : [canvas.width, canvas.height, 0, 0];
    camera.setViewOffset(fw, fh, ox + x, oy + y, 1, 1);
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
    const id = Math.round(out[1]);
    if (d.instanced) return this._handle(d.tile, d.rows[id]);
    // the row whose vertices hold `id`
    let lo = 0, hi = d.vstarts.length - 1;
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1;
      if (d.vstarts[mid] <= id) lo = mid; else hi = mid - 1;
    }
    return this._handle(d.tile, d.rows[lo]);
  }

  _pickMaterial(transparent, k) {
    const THREE = this.THREE;
    this._pickBase ??= new THREE.ShaderMaterial({
      side: THREE.DoubleSide,
      uniforms: { objectId: { value: 0 } },
      vertexShader: `
        flat varying int vId;
        #include <common>
        #include <logdepthbuf_pars_vertex>
        void main() {
          #include <begin_vertex>
          #include <project_vertex>
          #include <logdepthbuf_vertex>
          #ifdef USE_INSTANCING
            vId = gl_InstanceID;
          #else
            vId = gl_VertexID;
          #endif
        }`,
      fragmentShader: `
        uniform float objectId;
        flat varying int vId;
        #include <logdepthbuf_pars_fragment>
        void main() {
          #include <logdepthbuf_fragment>
          gl_FragColor = vec4(objectId, float(vId), 0.0, 1.0);
        }`,
    });
    this._pickMats ??= [];
    const m = (this._pickMats[k] ??= this._pickBase.clone());
    m.uniforms.objectId.value = k;
    return m;
  }

  _handle(t, row) {
    const p = t?.products;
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
      if (t.state === "ready") this._applyPaint(t, h.row, rgba);
    }
    this.dirty = true;
  }

  /** Show or hide every product of a type (upper case), loaded or not. */
  setTypeVisible(type, visible) {
    if (visible) this.hiddenTypes.delete(type);
    else this.hiddenTypes.add(type);
    for (const t of this.tiles) {
      if (t?.state !== "ready") continue;
      const p = t.products, ti = p.typeNames.indexOf(type);
      if (ti < 0) continue;
      for (let r = 0; r < p.count; r++) {
        if (p.type[r] !== ti) continue;
        if (visible) t.hidden.delete(r);
        else t.hidden.add(r);
      }
      this._hideQueue.add(t);
    }
    if (visible) for (const t of this.tiles) if (t && t.state !== "ready") t.hidden.clear();
    this.dirty = true;
  }

  /** The colour (0-255 x3) a type is drawn in, from a loaded tile; null when none is loaded. */
  typeColor(type) {
    for (const t of this.tiles) {
      if (t?.state !== "ready") continue;
      const p = t.products, ti = p.typeNames.indexOf(type), r = ti < 0 ? -1 : p.type.indexOf(ti);
      if (r < 0) continue;
      for (const d of t.drawables) {
        if (d.instanced) {
          const n = d.rows.indexOf(r);
          if (n >= 0) return [0, 1, 2].map((a) => Math.round(d.mesh.instanceColor.array[n * 3 + a] * 255));
        } else {
          const v = p.ranges[r * 8 + d.batch * 4];
          if (p.ranges[r * 8 + d.batch * 4 + 3]) return [...(d.orig?.get(r) ?? d.mesh.geometry.attributes.color.array.subarray(v * 4, v * 4 + 3))].slice(0, 3);
        }
      }
    }
    return null;
  }

  _applyPaint(t, r, rgba) {
    const p = t.products;
    for (const d of t.drawables) {
      if (d.instanced) continue;
      const at = r * 8 + d.batch * 4, [v0, vn] = [p.ranges[at], p.ranges[at + 1]];
      if (!p.ranges[at + 3]) continue;
      const attr = d.mesh.geometry.attributes.color;
      d.orig ??= new Map();
      if (rgba) {
        if (!d.orig.has(r)) d.orig.set(r, attr.array.slice(v0 * 4, (v0 + vn) * 4));
        for (let v = v0; v < v0 + vn; v++) attr.array.set(rgba, v * 4);
      } else if (d.orig.has(r)) {
        attr.array.set(d.orig.get(r), v0 * 4);
        d.orig.delete(r);
      }
      attr.needsUpdate = true;
    }
    this._eachInstance(t, r, (d, n) => {
      const col = d.mesh.instanceColor;
      d.origColor ??= new Map();
      if (rgba) {
        if (!d.origColor.has(n)) d.origColor.set(n, col.array.slice(n * 3, n * 3 + 3));
        col.array.set([rgba[0] / 255, rgba[1] / 255, rgba[2] / 255], n * 3);
      } else if (d.origColor.has(n)) {
        col.array.set(d.origColor.get(n), n * 3);
        d.origColor.delete(n);
      }
      col.needsUpdate = true;
    });
  }

  /**
   * A few tiles' hidden state into their buffers, a few milliseconds a frame:
   * hiding a type of hundreds of thousands of products never holds a frame up.
   */
  _syncSome(now) {
    if (!this._hideQueue.size) return;
    const order = [...(this._seen ?? []).filter((t) => this._hideQueue.has(t)), ...this._hideQueue];
    for (const t of order) {
      if (!this._hideQueue.delete(t)) continue;
      if (t.state === "ready") this._syncHidden(t);
      if (performance.now() - now > 4) break;
    }
    this.dirty = true;
  }

  /** Rebuild a tile's index and instance buffers from its hidden set. */
  _syncHidden(t) {
    const p = t.products, none = !t.hidden.size;
    for (const d of t.drawables) {
      if (d.instanced) {
        const m = d.mesh.instanceMatrix;
        if (!d.fullMat && none) continue;
        d.fullMat ??= m.array.slice();
        m.array.set(d.fullMat);
        d.rows.forEach((r, n) => t.hidden.has(r) && m.array.fill(0, n * 16, n * 16 + 16));
        m.needsUpdate = true;
        if (none) d.fullMat = null;
        continue;
      }
      const idx = d.mesh.geometry.index;
      if (!d.fullIdx && none) continue;
      d.fullIdx ??= idx.array.slice();
      idx.array.set(d.fullIdx);
      for (const r of t.hidden) {
        const at = r * 8 + d.batch * 4, t0 = p.ranges[at + 2], tn = p.ranges[at + 3];
        if (tn) idx.array.fill(0, t0 * 3, (t0 + tn) * 3);
      }
      idx.needsUpdate = true;
      if (none) d.fullIdx = null;
    }
  }

  _eachInstance(t, r, f) {
    const p = t.products, [first, n] = [p.instances[r * 2], p.instances[r * 2 + 1]];
    for (let k = first; k < first + n; k++) f(t.drawables[t.instRef[k * 2]], t.instRef[k * 2 + 1]);
  }

  /** World box of every tile known (loaded or not). */
  box() {
    const box = new this.THREE.Box3();
    for (const t of this.tiles) if (t?.box) box.union(t.box);
    return box;
  }

  dispose() {
    for (const t of this.tiles) if (t?.state === "ready") this._evict(t);
    for (const g of this.geometries.values()) g.dispose();
    for (const m of this.materials) m.dispose();
    this._acc?.dispose();
    this._pickRT?.dispose();
    this.tiles = [];
    this.group.removeFromParent();
  }
}

/** Attribute data stays on the GPU only. */
function dropArray() {
  this.array = null;
}
