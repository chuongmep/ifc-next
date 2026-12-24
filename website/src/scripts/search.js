// Search: "/" or Ctrl+K opens the dialog; the language's index (/search/<lang>.json) is fetched
// once. Every word must match the title, heading or text; title and heading matches rank first.
let index = null;

const esc = (s) => s.replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);
const fold = (s) => s.toLowerCase().normalize("NFD").replace(/[\u0300-\u036f]/g, "");

function score(entry, words) {
  const t = fold(entry.t), h = fold(entry.h), x = fold(entry.x);
  let s = 0;
  for (const w of words) {
    const inHead = h.includes(w), inTitle = t.includes(w), inText = x.includes(w);
    if (!inHead && !inTitle && !inText) return 0;
    s += (inHead ? 6 : 0) + (inTitle ? 4 : 0) + (inText ? 1 : 0) + (h.startsWith(w) ? 2 : 0);
  }
  return s;
}

function snippet(text, words) {
  const f = fold(text);
  const at = Math.max(0, Math.min(...words.map((w) => f.indexOf(w)).filter((i) => i >= 0)) - 40);
  let s = esc((at > 0 ? "…" : "") + text.slice(at, at + 160));
  for (const w of words) {
    if (w.length < 2) continue;
    s = s.replace(new RegExp(`(${w.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")})`, "gi"), "<mark>$1</mark>");
  }
  return s;
}

function render(list, q, dlg) {
  const words = fold(q).split(/\s+/).filter(Boolean);
  if (!words.length) { list.innerHTML = ""; return; }
  const hits = index.map((e) => [score(e, words), e]).filter(([s]) => s > 0).sort((a, b) => b[0] - a[0]).slice(0, 12);
  list.innerHTML = hits.length
    ? hits.map(([, e], i) => `<li role="option" aria-selected="${i === 0}"><a href="${e.u}"><b>${esc(e.h)}</b>` +
      (e.h !== e.t ? `<small>${esc(e.t)}</small>` : "") + `<span>${snippet(e.x, words)}</span></a></li>`).join("")
    : `<li class="empty">${esc(dlg.dataset.noresults)} “${esc(q)}”</li>`;
}

function move(list, by) {
  const items = [...list.querySelectorAll("li[role=option]")];
  if (!items.length) return;
  const i = items.findIndex((li) => li.getAttribute("aria-selected") === "true");
  const next = items[(i + by + items.length) % items.length];
  items.forEach((li) => li.setAttribute("aria-selected", String(li === next)));
  next.scrollIntoView({ block: "nearest" });
}

export function initSearch() {
  const dlg = document.querySelector("[data-search]");
  if (!dlg) return;
  const input = dlg.querySelector("input"), list = dlg.querySelector(".search-results");
  const open = async () => {
    if (!dlg.open) dlg.showModal();
    input.select();
    if (!index) {
      index = [];
      try { index = await (await fetch(`/search/${dlg.dataset.lang}.json`)).json(); } catch { /* offline */ }
      render(list, input.value, dlg);
    }
  };
  document.querySelectorAll("[data-search-open]").forEach((b) => b.addEventListener("click", open));
  document.addEventListener("keydown", (e) => {
    const typing = /^(INPUT|TEXTAREA|SELECT)$/.test(document.activeElement?.tagName) || document.activeElement?.isContentEditable;
    if ((e.key === "/" && !typing) || (e.key === "k" && (e.ctrlKey || e.metaKey))) { e.preventDefault(); open(); }
  });
  input.addEventListener("input", () => index && render(list, input.value, dlg));
  input.addEventListener("keydown", (e) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") { e.preventDefault(); move(list, e.key === "ArrowDown" ? 1 : -1); }
    if (e.key === "Enter") {
      e.preventDefault();
      const a = list.querySelector("li[aria-selected=true] a");
      if (a) { dlg.close(); location.href = a.href; }
    }
  });
  dlg.addEventListener("click", (e) => { if (e.target === dlg) dlg.close(); });
  list.addEventListener("click", (e) => { if (e.target.closest("a")) dlg.close(); });
}
