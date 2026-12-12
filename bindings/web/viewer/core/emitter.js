// Events: `on` returns a function that removes the listener.

/** `on(name, fn)` (returns a function that removes it), `once`, `off`, `emit`. */
export class Emitter {
  constructor() {
    this._listeners = new Map();
  }
  on(name, fn) {
    (this._listeners.get(name) ?? this._listeners.set(name, new Set()).get(name)).add(fn);
    return () => this.off(name, fn);
  }
  once(name, fn) {
    const off = this.on(name, (...a) => {
      off();
      fn(...a);
    });
    return off;
  }
  off(name, fn) {
    this._listeners.get(name)?.delete(fn);
  }
  emit(name, data) {
    for (const fn of [...(this._listeners.get(name) ?? [])]) {
      try {
        fn(data);
      } catch (e) {
        console.error(`ifcnext viewer: a "${name}" listener failed`, e);
      }
    }
  }
}
