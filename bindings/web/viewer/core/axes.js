// The model's axes and the scene's.
//
// IFC models are Z up; the scene (three.js) is Y up: model (x, y, z) is scene
// (x, z, -y). Tools that name an axis (section plane, section box) speak in
// the model's axes, as the user sees them in the authoring tool.

/** A model-axes vector as a scene vector (in place unless `out` is given). */
export const toScene = (v, out = v) => out.set(v.x, v.z, -v.y);
/** A scene vector as a model-axes vector (in place unless `out` is given). */
export const fromScene = (v, out = v) => out.set(v.x, -v.z, v.y);

/** A scene box in model axes. */
export function boxFromScene(THREE, b) {
  return new THREE.Box3().setFromPoints([fromScene(b.min.clone()), fromScene(b.max.clone())]);
}
/** A model-axes box in the scene. */
export function boxToScene(THREE, b) {
  return new THREE.Box3().setFromPoints([toScene(b.min.clone()), toScene(b.max.clone())]);
}
