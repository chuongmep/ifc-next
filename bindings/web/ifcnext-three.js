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
