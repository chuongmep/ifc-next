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
