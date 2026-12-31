// The little the pages need in the browser: theme, sidebar drawer, language switch, tabs,
// copy buttons, heading links, "on this page" highlight and search. No dependencies.
import { initSearch } from "./search.js";

const $ = (s, root = document) => root.querySelector(s);
const $$ = (s, root = document) => [...root.querySelectorAll(s)];
const store = {
  get: (k) => { try { return localStorage.getItem(k); } catch { return null; } },
  set: (k, v) => { try { localStorage.setItem(k, v); } catch { /* private mode */ } },
};

function theme() {
  $("[data-theme-toggle]")?.addEventListener("click", () => {
    const next = document.documentElement.dataset.theme === "dark" ? "light" : "dark";
    document.documentElement.dataset.theme = next;
    store.set("ifcnext-theme", next);
  });
}

function drawer() {
  const btn = $("[data-menu]"), scrim = $("[data-scrim]");
  if (!btn) return;
  const set = (open) => {
    document.body.classList.toggle("nav-open", open);
    btn.setAttribute("aria-expanded", String(open));
    scrim.hidden = !open;
  };
  btn.addEventListener("click", () => set(!document.body.classList.contains("nav-open")));
  scrim.addEventListener("click", () => set(false));
  $("#sidebar")?.addEventListener("click", (e) => { if (e.target.closest("a")) set(false); });
  document.addEventListener("keydown", (e) => { if (e.key === "Escape") set(false); });
  // the current page in view inside the sidebar (scrollIntoView would also scroll the page)
  const side = $("#sidebar"), cur = $("#sidebar a[aria-current]");
  if (side && cur) side.scrollTop = cur.offsetTop - side.clientHeight / 2;
}

function language() {
  const sel = $("[data-lang-switch]");
  if (!sel) return;
  sel.addEventListener("change", () => { location.href = sel.value + location.hash; });
}

/** Tabs: buttons from the panels' labels; the same label set switches together, remembered. */
function tabs() {
  const groups = $$("[data-tabs]");
  const keyOf = (g) => "ifcnext-tab:" + $$(":scope > .tab-panel", g).map((p) => p.dataset.label).join("|");
  const show = (g, label) => {
    for (const p of $$(":scope > .tab-panel", g)) p.hidden = p.dataset.label !== label;
    for (const b of $$(":scope > .tab-list > button", g)) b.setAttribute("aria-selected", String(b.textContent === label));
  };
  for (const g of groups) {
    const panels = $$(":scope > .tab-panel", g), list = $(":scope > .tab-list", g);
    if (!panels.length) continue;
    g.classList.add("ready");
    for (const p of panels) {
      const b = document.createElement("button");
      b.type = "button"; b.role = "tab"; b.textContent = p.dataset.label;
      b.addEventListener("click", () => {
        store.set(keyOf(g), p.dataset.label);
        for (const o of groups) if (keyOf(o) === keyOf(g)) show(o, p.dataset.label);
      });
      list.append(b);
    }
    const saved = store.get(keyOf(g));
    show(g, panels.some((p) => p.dataset.label === saved) ? saved : panels[0].dataset.label);
  }
}

/** Copy buttons on code blocks; shell blocks copy only the commands, without "$ ". */
function tables() {
  for (const t of $$(".prose table")) {
    if (t.parentElement.classList.contains("table-wrap")) continue;
    const w = document.createElement("div");
    w.className = "table-wrap";
    t.before(w);
    w.append(t);
  }
}

function copyButtons() {
  for (const mark of $$(".code-tested")) mark.textContent = "✓ " + document.body.dataset.tested;
  const [copy, copied] = [document.body.dataset.copy || "Copy", document.body.dataset.copied || "Copied"];
  for (const box of $$(".code")) {
    const pre = $("pre", box);
    const b = document.createElement("button");
    b.type = "button"; b.className = "copy"; b.setAttribute("aria-label", copy); b.title = copy;
    b.addEventListener("click", async () => {
      const lines = $$(".line", pre);
      const cmds = lines.filter((l) => l.classList.contains("cmd"));
      const text = cmds.length
        ? cmds.map((l) => l.textContent.replace(/^(\$|PS>) /, "")).join("\n")
        : (lines.length ? lines.map((l) => l.textContent).join("\n") : pre.textContent);
      try { await navigator.clipboard.writeText(text); b.classList.add("done"); b.title = copied; } catch { /* no permission */ }
      setTimeout(() => { b.classList.remove("done"); b.title = copy; }, 1600);
    });
    box.append(b);
  }
}

/** A "#" link on every h2/h3, and the current section marked in "on this page". */
function headings() {
  const heads = $$(".prose h2[id], .prose h3[id]");
  for (const h of heads) {
    const a = document.createElement("a");
    a.className = "anchor"; a.href = "#" + h.id; a.setAttribute("aria-label", "Link to this section");
    h.append(a);
  }
  const links = $$(".toc a");
  if (!links.length || !("IntersectionObserver" in window)) return;
  const visible = new Map();
  const io = new IntersectionObserver((entries) => {
    for (const e of entries) visible.set(e.target.id, e.isIntersecting);
    const first = heads.find((h) => visible.get(h.id));
    if (first) for (const a of links) a.classList.toggle("on", a.hash === "#" + first.id);
  }, { rootMargin: "-72px 0px -60% 0px" });
  heads.forEach((h) => io.observe(h));
}

theme();
drawer();
language();
tabs();
tables();
copyButtons();
headings();
initSearch();
