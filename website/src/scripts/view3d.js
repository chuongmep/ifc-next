// <View3D>: the ifcnext viewer (bindings/web, copied to /engine/ by tools/copy-engine.mjs) on an
// IFC file, started when the figure comes near the screen (or when its button is pressed).
const ENGINE = "/engine/";
let modules = null;

/** The viewer and three.js, fetched once per page, on first use. */
function load() {
  modules ??= Promise.all([
    import(/* @vite-ignore */ `${ENGINE}ifcnext-viewer.js`),
    import(/* @vite-ignore */ `${ENGINE}three.module.js`),
  ]);
  return modules;
}

const theme = () => (document.documentElement.dataset.theme === "dark" ? "dark" : "light");

export function mountAll() {
  const figs = document.querySelectorAll("[data-view3d]:not([data-state])");
  const io = "IntersectionObserver" in window
    ? new IntersectionObserver((entries) => {
      for (const e of entries) if (e.isIntersecting) { io.unobserve(e.target); start(e.target); }
    }, { rootMargin: "200px 0px" })
    : null;
  for (const fig of figs) {
    fig.dataset.state = "idle";
    fig.querySelector(".view3d-start")?.addEventListener("click", () => start(fig));
    openOwn(fig);
    pageScroll(fig);
    io ? io.observe(fig) : start(fig);
  }
}

async function start(fig) {
  if (fig.dataset.state !== "idle") return fig.ready;
  let done;
  fig.ready = new Promise((r) => (done = r));
  fig.dataset.state = "loading";
  const stage = fig.querySelector(".view3d-stage");
  const label = fig.querySelector(".view3d-pick span");
  try {
    const [{ Viewer, prettyType }, THREE] = await load();
    const full = fig.dataset.tools === "full";
    const locale = document.documentElement.lang.split("-")[0] || "en";
    const viewer = await Viewer.create(stage, {
      locale,
      // Keep a language override in one guide from affecting other translations.
      extensionOptions: { "ifc.settings": { storageKey: `ifcnext-docs:settings:${locale}` } },
      three: THREE,
      theme: theme(),
      console: false,
      splash: false,
      contextMenu: full,
      status: full,
      // `extensions: undefined` would replace the default list with none: leave the key out instead.
      ...(full ? {} : { extensions: ["ifc.navCube"] }),
      toolbar: full ? "bottom" : { position: "bottom", size: "sm", collapsed: true, remember: false },
    });
    viewer.setTokens({ accent: "#14967e", selection: "#f59e0b" }); // brand teal, amber selection
    fig.dataset.state = "opening";
    viewer.on("loading", ({ fraction }) => {
      if (fig.dataset.state === "opening" && fraction < 1) label.textContent = `${fig.dataset.opening} ${fig.dataset.src.split("/").pop()}… ${Math.round((fraction || 0) * 100)}%`;
    });
    follow(viewer);
    wire(fig, viewer, label, prettyType);
    fig.viewer = viewer;
    await viewer.load(fig.dataset.src);
    fig.dataset.state = "ready";
    done(viewer);
    if (!fig.classList.contains("picked")) label.textContent = fig.dataset.hint;
  } catch (e) {
    fig.dataset.state = "error";
    label.textContent = `${fig.dataset.viewError}${fig.viewer ? " · " + fig.viewer.errorText(e) : ""}`;
    console.warn("View3D:", e);
    done(fig.viewer);
  }
}

/** The wheel scrolls the page, also over the model, and zooms only with Ctrl or Cmd held (a pinch on
 *  a trackpad arrives as Ctrl + wheel). A wheel without the key shows how to zoom. */
function pageScroll(fig) {
  const stage = fig.querySelector(".view3d-stage");
  const hint = stage.querySelector(".view3d-zoom");
  if (/Mac/.test(navigator.platform)) hint.textContent = hint.textContent.replace("Ctrl", "\u2318");
  let timer;
  const show = (on) => {
    clearTimeout(timer);
    hint.classList.toggle("show", on);
    if (on) timer = setTimeout(show, 1200, false);
  };
  // in the capture phase, before the viewer's own listener on the canvas, which would zoom
  stage.addEventListener("wheel", (e) => {
    if (e.target.tagName !== "CANVAS") return; // a panel of the viewer scrolls its own list
    if (e.ctrlKey || e.metaKey) return show(false);
    e.stopPropagation();
    show(true);
  }, { capture: true, passive: true });
}

/** `<View3D open>`: the reader's own file, from the button or dropped on the view. It is read in
 *  the browser; nothing is uploaded. */
function openOwn(fig) {
  const input = fig.querySelector(".view3d-open input");
  if (!input) return;
  const label = fig.querySelector(".view3d-pick span");
  const show = async (file) => {
    if (!file) return;
    const viewer = fig.viewer || (await start(fig)) || fig.viewer;
    if (!viewer) return;
    label.textContent = `${fig.dataset.opening} ${file.name}…`;
    fig.classList.remove("picked");
    try {
      await viewer.load(file, { name: file.name });
      fig.dataset.state = "ready";
      fig.querySelector(".view3d-name").textContent = file.name;
      label.textContent = `${file.name} · ${fig.dataset.hint}`;
    } catch (e) {
      label.textContent = `${fig.dataset.openError} ${file.name} · ${viewer.errorText(e)}`;
    }
  };
  input.addEventListener("change", () => (show(input.files?.[0]), (input.value = "")));
  fig.addEventListener("dragover", (e) => { e.preventDefault(); fig.classList.add("dragging"); });
  fig.addEventListener("dragleave", () => fig.classList.remove("dragging"));
  fig.addEventListener("drop", (e) => {
    e.preventDefault();
    fig.classList.remove("dragging");
    show(e.dataTransfer?.files?.[0]);
  });
}

/** The site's light/dark switch drives the viewer's theme. */
function follow(viewer) {
  new MutationObserver(() => viewer.setTheme(theme()))
    .observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme"] });
}

/** Fit button, and the type and name of the element clicked. */
function wire(fig, viewer, label, prettyType) {
  const hint = fig.dataset.hint;
  fig.querySelector(".view3d-fit")?.addEventListener("click", () => viewer.fit());
  viewer.on("selection", async ({ product }) => {
    if (!product) { label.textContent = hint; fig.classList.remove("picked"); return; }
    const type = prettyType ? prettyType(product.type) : product.type;
    label.textContent = type;
    fig.classList.add("picked");
    try {
      const r = await viewer.properties(product);
      const name = r?.entity?.args?.[2];
      if (viewer.selection.at(-1) === product) label.textContent = name ? `${type} · ${name}` : type;
    } catch { /* type only */ }
  });
}
