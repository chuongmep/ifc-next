// ifc.stats

import { el, fmt } from "../core/dom.js";
import { Extension } from "./extension.js";

/** Elements, triangles, tiles, GPU memory and load time, in a corner. */
export class StatsExtension extends Extension {
  load() {
    const v = this.viewer;
    this.box = this.addOverlay(el("dl.ifc-stats.ifc-surface"));
    const tick = () => {
      const m = v.model, i = v.info;
      if (!m || !i.products) return (this.box.hidden = true); // nothing to show before the manifest
      this.box.hidden = false;
      const tiles = m.tiles.filter((t) => t?.state === "ready").length;
      const rows = [
        i.schema && ["stats.schema", i.schema],
        ["stats.elements", i.done != null && i.done < i.products ? `${fmt(i.done)} / ${fmt(i.products)}` : fmt(i.products)],
        ["stats.triangles", fmt(m.triangles().all)],
        ["stats.tiles", `${tiles} / ${m.tiles.length}`],
        ["stats.gpu", `${Math.round(m.bytes / 1e6)} MB`],
        i.loadedMs && ["stats.loaded", i.loadedMs < 10000 ? `${Math.round(i.loadedMs)} ms` : `${(i.loadedMs / 1000).toFixed(1)} s`],
        ["stats.threads", v.engine.threads],
      ].filter(Boolean);
      this.box.replaceChildren(...rows.flatMap(([k, val]) => [el("dt", { text: this.t(k) }), el("dd", { text: val })]));
    };
    const id = setInterval(tick, 500);
    this.onCleanup(() => clearInterval(id));
    tick();
  }
}
