// Mouse, touch and wheel navigation: orbit, pan, zoom to the cursor, fly to.

/**
 * Mouse, touch and wheel: left drag orbits (pans with the pan tool or Shift;
 * draws a selection rectangle with the select tool or Ctrl), right drag pans,
 * middle drag pans (orbits with the select tool), the wheel zooms toward the surface under the
 * mouse; two fingers pinch and pan. Orbit turns around the point under the
 * mouse (`pivot`), or around the selection (`orbitSelection`); the camera
 * never rolls.
 */
export class Navigation {
  constructor(viewer, options) {
    this.viewer = viewer;
    const THREE = viewer.THREE;
    Object.assign(this, { zoomSpeed: 1, orbitSpeed: 1, invertZoom: false, pivot: true, orbitSelection: true, flySpeed: 1 }, options);
    this.enabled = true;
    this.tool = "orbit";
    this.target = new THREE.Vector3();
    this.userMoved = false;
    this._v = { a: new THREE.Vector3(), b: new THREE.Vector3(), q: new THREE.Quaternion(), q2: new THREE.Quaternion(), up: new THREE.Vector3(0, 1, 0) };
    this._pointers = new Map();
    const c = viewer.canvas;
    this._on = [
      [c, "pointerdown", (e) => this._down(e)],
      [c, "pointermove", (e) => this._move(e)],
      [c, "pointerup", (e) => this._up(e)],
      [c, "pointercancel", (e) => this._up(e, true)],
      [c, "contextmenu", (e) => e.preventDefault()],
      [c, "wheel", (e) => this._wheel(e), { passive: false }],
      [c, "dblclick", (e) => this._dbl(e)],
    ];
    for (const [t, n, f, o] of this._on) t.addEventListener(n, f, o);
  }

  dispose() {
    for (const [t, n, f, o] of this._on) t.removeEventListener(n, f, o);
    this._marquee?.remove();
  }

  setTool(tool) {
    this.tool = tool;
    this.viewer.root.dataset.tool = tool;
    this.viewer.emit("tool", { tool });
  }

  _xy(e) {
    const r = this.viewer.canvas.getBoundingClientRect();
    return [e.clientX - r.left, e.clientY - r.top];
  }

  /** The point to turn or zoom about at (x, y): the surface there, else where the ray enters the model, else the target. */
  pointAt(x, y) {
    const v = this.viewer, THREE = v.THREE;
    const hit = v.hitTest(x, y);
    if (hit) return hit.point;
    const r = v.canvas.getBoundingClientRect(), ray = new THREE.Raycaster();
    ray.setFromCamera(new THREE.Vector2((x / r.width) * 2 - 1, 1 - (y / r.height) * 2), v.camera);
    const box = v.model?.box();
    return (box && !box.isEmpty() && ray.ray.intersectBox(box, new THREE.Vector3())) || this.target.clone();
  }

  _down(e) {
    if (!this.enabled) return;
    this.viewer.canvas.setPointerCapture(e.pointerId);
    const [x, y] = this._xy(e);
    this._pointers.set(e.pointerId, { x, y, x0: x, y0: y, button: e.button });
    this._anim = null;
    if (this._pointers.size === 1) {
      this._drag = { x0: x, y0: y, moved: false, button: e.button, mode: null, pivot: null };
    } else {
      // a second finger: a pinch; a rectangle being drawn is dropped
      if (this._marquee) this._marquee.hidden = true;
      delete this.viewer.root.dataset.dragging;
      this._drag = { touch2: true, moved: true };
      this._pinch = null;
    }
  }

  _move(e) {
    const p = this._pointers.get(e.pointerId);
    if (!p || !this._drag) return;
    const [x, y] = this._xy(e);
    const dx = x - p.x, dy = y - p.y;
    p.x = x;
    p.y = y;
    const d = this._drag;
    if (this._pointers.size >= 2) return this._touch2();
    if (!d.moved) {
      if (Math.hypot(x - d.x0, y - d.y0) < 4) return;
      d.moved = true;
      const selectTool = this.tool === "select";
      if (d.button === 0 && (selectTool || e.ctrlKey || e.metaKey)) {
        // a selection rectangle; Shift adds to the selection, Alt takes out of it
        d.mode = "rect";
        d.add = e.shiftKey;
        d.remove = e.altKey;
        this.viewer.root.dataset.dragging = "rect";
        this._rect(d, x, y);
        return;
      }
      const pan = d.button === 2 || (d.button === 1 && !selectTool) || (d.button === 0 && e.shiftKey) || this.tool === "pan";
      d.mode = pan ? "pan" : "orbit";
      // orbit turns around the selection when there is one (`orbitSelection`),
      // else around the point under the mouse (`pivot`) or the target
      const sel = !pan && this.orbitSelection ? this.viewer.selectionCenter() : null;
      d.pivot = sel ?? (this.pivot || pan ? this.pointAt(d.x0, d.y0) : this.target.clone());
      this.viewer.root.dataset.dragging = d.mode;
      this.userMoved = true;
    }
    if (d.mode === "rect") return this._rect(d, x, y);
    if (d.mode === "orbit") this.orbit(dx, dy, d.pivot);
    else this.pan(dx, dy, d.pivot);
  }

  _up(e, cancel = false) {
    const p = this._pointers.get(e.pointerId);
    this._pointers.delete(e.pointerId);
    try {
      this.viewer.canvas.releasePointerCapture(e.pointerId);
    } catch { /* not captured */ }
    const d = this._drag;
    if (!this._pointers.size || d?.touch2) {
      // the last finger up, or one finger of a pinch: the one left does nothing until lifted
      this._drag = null;
      delete this.viewer.root.dataset.dragging;
    }
    if (d?.mode === "rect") {
      this._marquee.hidden = true;
      if (!cancel && p) this.viewer.selectRect(d.x0, d.y0, p.x, p.y, { add: d.add, remove: d.remove });
      return;
    }
    if (!d || cancel || d.moved || !p) return;
    if (p.button === 0) this.viewer._click(p.x, p.y, e);
    else if (p.button === 2) this.viewer._contextMenu(p.x, p.y, e);
  }

  // the rectangle drawn while selecting: solid left to right (wholly inside),
  // dashed right to left (touching)
  _rect(d, x, y) {
    const m = (this._marquee ??= this.viewer.root.appendChild(document.createElement("div")));
    m.className = "ifc-marquee";
    m.hidden = false;
    m.dataset.mode = x < d.x0 ? "crossing" : "window";
    const r = this.viewer.canvas.getBoundingClientRect(), root = this.viewer.root.getBoundingClientRect();
    Object.assign(m.style, {
      left: `${Math.min(x, d.x0) + r.left - root.left}px`, top: `${Math.min(y, d.y0) + r.top - root.top}px`,
      width: `${Math.abs(x - d.x0)}px`, height: `${Math.abs(y - d.y0)}px`,
    });
  }

  _dbl(e) {
    // double click: fly to the surface there, a little closer
    const [x, y] = this._xy(e);
    const hit = this.viewer.hitTest(x, y);
    if (!hit) return;
    const cam = this.viewer.camera, k = 0.5;
    const to = hit.point.clone().sub(cam.position).multiplyScalar(k);
    this.flyTo(cam.position.clone().add(to), hit.point, { keepDirection: true });
  }

  _touch2() {
    const [a, b] = [...this._pointers.values()];
    const mx = (a.x + b.x) / 2, my = (a.y + b.y) / 2, dist = Math.hypot(a.x - b.x, a.y - b.y);
    if (!this._pinch) {
      this._pinch = { mx, my, dist, point: this.pointAt(mx, my) };
      this.userMoved = true;
      return;
    }
    const P = this._pinch;
    this.pan(mx - P.mx, my - P.my, P.point);
    if (dist > 0 && P.dist > 0) this.zoomAbout(P.point, P.dist / dist);
    Object.assign(P, { mx, my, dist });
  }

  _wheel(e) {
    if (!this.enabled || !this.viewer.model) return;
    e.preventDefault();
    const [x, y] = this._xy(e);
    // a pick a gesture (the point stays under the mouse while it zooms), and
    // again each time the camera halved its distance to it: more detail shows
    const z = this._zoomAt, cam = this.viewer.camera;
    if (!z || Math.hypot(x - z.x, y - z.y) > 2 || performance.now() - z.t > 400 || cam.position.distanceTo(z.point) < z.from / 2) {
      const point = this.pointAt(x, y);
      this._zoomAt = { x, y, point, from: cam.position.distanceTo(point) };
    }
    this._zoomAt.t = performance.now();
    const px = e.deltaMode === 1 ? 33 : e.deltaMode === 2 ? 800 : 1;
    const dy = Math.max(-300, Math.min(300, e.deltaY * px)) * (this.invertZoom ? -1 : 1);
    this.zoomAbout(this._zoomAt.point, Math.exp(dy * 0.002 * this.zoomSpeed));
    this.userMoved = true;
    this._anim = null;
  }

  /** Scale camera and target about `p` by `k` (< 1 comes closer); never into `p`, never out of sight of the model. */
  zoomAbout(p, k) {
    const v = this.viewer, cam = v.camera, box = v.model?.box();
    if (k > 1 && box && !box.isEmpty() && box.distanceToPoint(cam.position) * k > box.getSize(this._v.a).length() * 20) return;
    if (k < 1 && cam.position.distanceTo(p) * k < cam.far * 1e-5) return;
    cam.position.sub(p).multiplyScalar(k).add(p);
    this.target.sub(p).multiplyScalar(k).add(p);
  }

  /** Turn about `pivot` by a drag of (dx, dy) pixels: around the vertical, and up or down (never over the top). */
  orbit(dx, dy, pivot = this.target) {
    const cam = this.viewer.camera, { a, q, q2, up } = this._v;
    const s = 0.005 * this.orbitSpeed;
    q.setFromAxisAngle(up, -dx * s);
    const right = a.set(1, 0, 0).applyQuaternion(cam.quaternion);
    q2.setFromAxisAngle(right, -dy * s);
    const fwd = this._v.b.set(0, 0, -1).applyQuaternion(cam.quaternion).applyQuaternion(q2);
    if (Math.abs(fwd.dot(up)) > 0.998) q2.identity();
    q.multiply(q2);
    cam.position.sub(pivot).applyQuaternion(q).add(pivot);
    this.target.sub(pivot).applyQuaternion(q).add(pivot);
    cam.quaternion.premultiply(q);
  }

  /** Move the camera so the point `at` follows a drag of (dx, dy) pixels. */
  pan(dx, dy, at = this.target) {
    const v = this.viewer, cam = v.camera, { a, b } = this._v;
    const fwd = a.set(0, 0, -1).applyQuaternion(cam.quaternion);
    const depth = Math.max(b.copy(at).sub(cam.position).dot(fwd), cam.near);
    const h = v.canvas.getBoundingClientRect().height || 1;
    const wpp = (2 * depth * Math.tan((cam.fov * Math.PI) / 360)) / h;
    const move = b.set(-dx * wpp, dy * wpp, 0).applyQuaternion(cam.quaternion);
    cam.position.add(move);
    this.target.add(move);
  }

  /** The rotation of an upright camera in the direction `dir` from its target. */
  rotationFor(dir) {
    const THREE = this.viewer.THREE;
    const up = Math.abs(dir.y) > 0.999 ? new THREE.Vector3(0, 0, dir.y > 0 ? -1 : 1) : this._v.up;
    return new THREE.Quaternion().setFromRotationMatrix(new THREE.Matrix4().lookAt(dir, new THREE.Vector3(), up));
  }

  /** Move the camera to `position` looking at `target`, animated unless `animate` is false. */
  flyTo(position, target, { animate = true, keepDirection = false } = {}) {
    const THREE = this.viewer.THREE, cam = this.viewer.camera;
    const end = new THREE.Quaternion();
    end.copy(keepDirection ? cam.quaternion : this.rotationFor(position.clone().sub(target).normalize()));
    const ms = animate ? 380 / Math.max(this.flySpeed, 0.05) : 0;
    if (!ms) {
      cam.position.copy(position);
      cam.quaternion.copy(end);
      this.target.copy(target);
      this._anim = null;
      return;
    }
    this._anim = { t0: null, ms, p0: cam.position.clone(), p1: position.clone(), q0: cam.quaternion.clone(), q1: end, g0: this.target.clone(), g1: target.clone() };
  }

  /** Called every frame by the viewer: advances an animation. */
  update(time) {
    const A = this._anim;
    if (!A) return;
    A.t0 ??= time;
    const t = Math.min(1, (time - A.t0) / A.ms), k = 1 - Math.pow(1 - t, 3);
    const cam = this.viewer.camera;
    cam.position.lerpVectors(A.p0, A.p1, k);
    cam.quaternion.slerpQuaternions(A.q0, A.q1, k);
    this.target.lerpVectors(A.g0, A.g1, k);
    if (t >= 1) this._anim = null;
  }
}
