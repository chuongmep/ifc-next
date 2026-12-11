/* ifcnext docs — shared chrome (top bar, sidebar, table of contents, search,
 * copy buttons, tabs, theme). Pages only contain their own content, so the
 * site needs no build step and also works when opened from disk. */
(function () {
  "use strict";

  var NAV = [
    ["Get started", [
      ["introduction", "Introduction"],
      ["quickstart", "Quickstart"],
      ["installation", "Installation"],
      ["concepts", "Core concepts"],
    ]],
    ["Guides", [
      ["querying", "Querying elements"],
      ["large-models", "Large models (100+ GB)"],
      ["cloud-storage", "Read from S3, Azure, HTTP", "new"],
      ["geometry", "Geometry & conversion"],
      ["web-viewer", "Web viewer & UI framework", "new"],
      ["create-ifc", "Create IFC files", "new"],
      ["edit-ifc", "Edit IFC files", "new"],
      ["agents", "AI agents & automation"],
      ["recipes", "Recipes"],
    ]],
    ["Reference", [
      ["cli", "CLI reference"],
      ["c-abi", "C ABI & operations"],
      ["errors", "Errors & exit codes"],
      ["logging", "Logging & bug reports", "new"],
    ]],
    ["Integrations", [
      ["bindings", "Language bindings", "beta"],
      ["ifc-export", "Export IFC from any app", "beta"],
    ]],
    ["Servers", [
      ["self-hosting", "Self-hosting", "new"],
      ["http-api", "HTTP API", "new"],
      ["mcp", "MCP server for AI agents", "new"],
    ]],
    ["SDK guides", [
      ["sdk-python", "Python"],
      ["sdk-javascript", "JavaScript / TypeScript"],
      ["sdk-csharp", "C# / .NET"],
      ["sdk-cpp", "C++"],
      ["sdk-c", "C"],
      ["sdk-rust", "Rust"],
      ["sdk-java", "Java", "draft"],
      ["sdk-kotlin", "Kotlin", "draft"],
      ["sdk-go", "Go", "draft"],
      ["sdk-swift", "Swift", "draft"],
      ["sdk-ruby", "Ruby", "draft"],
      ["sdk-php", "PHP", "draft"],
    ]],
    ["Project", [
      ["architecture", "Architecture"],
      ["benchmarks", "Benchmarks"],
      ["geometry-fixes", "Geometry fixes"],
      ["roadmap", "Roadmap & limits"],
      ["faq", "FAQ & troubleshooting"],
      ["contributing", "Contributing"],
      ["releasing", "CI/CD & releasing", "new"],
      ["vi", "Tiếng Việt: bắt đầu nhanh"],
    ]],
  ];
  var PAGES = [];
  NAV.forEach(function (s) { s[1].forEach(function (p) { PAGES.push({ slug: p[0], title: p[1], tag: p[2], section: s[0] }); }); });
  window.IFCNEXT_NAV = NAV;

  // The source repository (top-bar GitHub button). Change it here only.
  var REPO = "https://github.com/chuongmep/ifc-next";
  window.IFCNEXT_REPO = REPO;

  var body = document.body;
  var root = body.getAttribute("data-root") || "";
  var current = body.getAttribute("data-page") || "";
  var isDocs = body.classList.contains("docs");
  var docHref = function (slug) { return root + "docs/" + slug + ".html"; };

  // ---------- theme ----------
  var saved = null;
  try { saved = localStorage.getItem("ifcnext-theme"); } catch (e) { /* file:// in some browsers */ }
  var prefersDark = window.matchMedia && window.matchMedia("(prefers-color-scheme: dark)").matches;
  document.documentElement.setAttribute("data-theme", saved || (prefersDark ? "dark" : "light"));

  var ICON = {
    search: '<svg class="icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><circle cx="11" cy="11" r="7"/><path d="m20 20-3.5-3.5"/></svg>',
    moon: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M21 12.8A9 9 0 1 1 11.2 3a7 7 0 0 0 9.8 9.8z"/></svg>',
    github: '<svg viewBox="0 0 16 16" fill="currentColor" aria-hidden="true"><path d="M8 0C3.58 0 0 3.58 0 8c0 3.54 2.29 6.53 5.47 7.59.4.07.55-.17.55-.38 0-.19-.01-.82-.01-1.49-2.01.37-2.53-.49-2.69-.94-.09-.23-.48-.94-.82-1.13-.28-.15-.68-.52-.01-.53.63-.01 1.08.58 1.23.82.72 1.21 1.87.87 2.33.66.07-.52.28-.87.51-1.07-1.78-.2-3.64-.89-3.64-3.95 0-.87.31-1.59.82-2.15-.08-.2-.36-1.02.08-2.12 0 0 .67-.21 2.2.82.64-.18 1.32-.27 2-.27.68 0 1.36.09 2 .27 1.53-1.04 2.2-.82 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.27.82 2.15 0 3.07-1.87 3.75-3.65 3.95.29.25.54.73.54 1.48 0 1.07-.01 1.93-.01 2.2 0 .21.15.46.55.38A8.013 8.013 0 0 0 16 8c0-4.42-3.58-8-8-8z"/></svg>',
    menu: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M4 6h16M4 12h16M4 18h16"/></svg>',
    mark: '<svg class="logo-mark" viewBox="0 0 32 32"><rect width="32" height="32" rx="8" fill="#0e7c66"/><path d="M8 22V12l8-5 8 5v10l-8 5z" fill="none" stroke="#fff" stroke-width="2" stroke-linejoin="round"/><path d="M8 12l8 5 8-5M16 17v10" fill="none" stroke="#9fe6d3" stroke-width="2" stroke-linejoin="round"/></svg>',
  };

  // ---------- top bar ----------
  var top = document.createElement("header");
  top.className = "topbar";
  top.innerHTML =
    (isDocs ? '<button class="iconbtn menu-btn" aria-label="Menu">' + ICON.menu + "</button>" : "") +
    '<a class="logo" href="' + root + 'index.html">' + ICON.mark + "ifcnext <small>v0.1</small></a>" +
    '<nav class="topnav">' +
    '<a href="' + docHref("introduction") + '"' + (isDocs ? ' class="active"' : "") + ">Docs</a>" +
    '<a href="' + docHref("cli") + '">CLI</a>' +
    '<a href="' + docHref("bindings") + '">SDK</a>' +
    '<a href="' + docHref("http-api") + '">API</a>' +
    '<a href="' + docHref("mcp") + '">MCP</a>' +
    '<a href="' + docHref("self-hosting") + '">Self-host</a>' +
    '<a href="' + docHref("benchmarks") + '">Benchmarks</a>' +
    '<a href="' + docHref("roadmap") + '">Roadmap</a>' +
    "</nav><span class=\"spacer\"></span>" +
    '<div class="search">' + ICON.search +
    '<input type="search" placeholder="Search docs" aria-label="Search docs" autocomplete="off">' +
    '<span class="hint"><kbd>/</kbd></span><div class="results" role="listbox"></div></div>' +
    '<a class="iconbtn github" href="' + REPO + '" target="_blank" rel="noopener" aria-label="Source code on GitHub" title="Source code on GitHub">' + ICON.github + "</a>" +
    '<button class="iconbtn theme" aria-label="Toggle dark mode" title="Toggle dark mode">' + ICON.moon + "</button>";
  body.insertBefore(top, body.firstChild);

  top.querySelector(".theme").addEventListener("click", function () {
    var next = document.documentElement.getAttribute("data-theme") === "dark" ? "light" : "dark";
    document.documentElement.setAttribute("data-theme", next);
    try { localStorage.setItem("ifcnext-theme", next); } catch (e) { /* ignore */ }
  });
  var menuBtn = top.querySelector(".menu-btn");
  if (menuBtn) menuBtn.addEventListener("click", function () { body.classList.toggle("nav-open"); });

  // ---------- helpers ----------
  function slugify(t) {
    return t.toLowerCase().replace(/[`'"’]/g, "").replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "");
  }
  function esc(s) { return s.replace(/[&<>"]/g, function (c) { return { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[c]; }); }

  var main = document.querySelector("main");

  // ---------- docs chrome ----------
  if (isDocs && main) {
    var layout = document.createElement("div");
    layout.className = "layout";
    var side = document.createElement("aside");
    side.className = "sidebar";
    var html = "";
    NAV.forEach(function (s) {
      html += "<h4>" + s[0] + "</h4>";
      s[1].forEach(function (p) {
        html += '<a href="' + docHref(p[0]) + '"' + (p[0] === current ? ' class="active" aria-current="page"' : "") + ">" +
          p[1] + (p[2] ? ' <span class="tag ' + p[2] + '">' + p[2] + "</span>" : "") + "</a>";
      });
    });
    side.innerHTML = html;
    var toc = document.createElement("nav");
    toc.className = "toc";
    main.classList.add("content");
    main.parentNode.insertBefore(layout, main);
    layout.appendChild(side);
    layout.appendChild(main);
    layout.appendChild(toc);

    var idx = -1;
    PAGES.forEach(function (p, i) { if (p.slug === current) idx = i; });
    if (idx >= 0) {
      var crumb = document.createElement("div");
      crumb.className = "breadcrumb";
      crumb.textContent = "Docs / " + PAGES[idx].section;
      main.insertBefore(crumb, main.firstChild);
      var pager = document.createElement("div");
      pager.className = "pager";
      var prev = PAGES[idx - 1], next = PAGES[idx + 1];
      pager.innerHTML =
        (prev ? '<a class="prev" href="' + docHref(prev.slug) + '"><small>← Previous</small>' + prev.title + "</a>" : "") +
        (next ? '<a class="next" href="' + docHref(next.slug) + '"><small>Next →</small>' + next.title + "</a>" : "");
      main.appendChild(pager);
    }
    var updated = body.getAttribute("data-updated");
    var foot = document.createElement("div");
    foot.className = "page-foot";
    foot.innerHTML = "ifcnext 0.1 · LGPL-3.0-or-later" + (updated ? " · Last reviewed " + updated : "") +
      ' · Examples marked <span style="color:var(--brand)">✓ verified</span> are run against the real binary by <code>site/tools/check.mjs</code>.';
    main.appendChild(foot);

    // heading anchors + toc
    var heads = main.querySelectorAll("h2, h3");
    var tocHtml = heads.length ? "<h5>On this page</h5>" : "";
    heads.forEach(function (h) {
      if (!h.id) h.id = slugify(h.textContent);
      var a = document.createElement("a");
      a.className = "anchor"; a.href = "#" + h.id; a.textContent = "#"; a.setAttribute("aria-hidden", "true");
      h.insertBefore(a, h.firstChild);
      tocHtml += '<a href="#' + h.id + '" class="' + (h.tagName === "H3" ? "l3" : "l2") + '">' + esc(h.textContent.replace(/^#/, "")) + "</a>";
    });
    toc.innerHTML = tocHtml;
    var tocLinks = toc.querySelectorAll("a");
    if ("IntersectionObserver" in window && heads.length) {
      var visible = {};
      var obs = new IntersectionObserver(function (entries) {
        entries.forEach(function (e) { visible[e.target.id] = e.isIntersecting; });
        var first = null;
        heads.forEach(function (h) { if (!first && visible[h.id]) first = h.id; });
        if (first) tocLinks.forEach(function (a) { a.classList.toggle("on", a.getAttribute("href") === "#" + first); });
      }, { rootMargin: "-70px 0px -60% 0px" });
      heads.forEach(function (h) { obs.observe(h); });
    }
    side.addEventListener("click", function (e) { if (e.target.closest("a")) body.classList.remove("nav-open"); });
    var act = side.querySelector("a.active");
    if (act && act.scrollIntoView) act.scrollIntoView({ block: "center" });
  }

  // ---------- tables: wrap for horizontal scroll ----------
  document.querySelectorAll("main table").forEach(function (t) {
    if (t.parentNode.classList.contains("table-wrap")) return;
    var w = document.createElement("div");
    w.className = "table-wrap";
    t.parentNode.insertBefore(w, t);
    w.appendChild(t);
  });

  // ---------- code: light highlighting, copy, verified marks ----------
  document.querySelectorAll("pre").forEach(function (pre) {
    var code = pre.querySelector("code") || pre;
    var lang = pre.getAttribute("data-lang") || "";
    if (lang === "sh" || lang === "ps") {
      code.innerHTML = code.innerHTML.split("\n").map(function (line) {
        if (/^\s*#/.test(line)) return '<span class="c">' + line + "</span>";
        if (/^\$ /.test(line)) return '<span class="p">$ </span>' + line.slice(2);
        if (pre.hasAttribute("data-verify")) return '<span class="o">' + line + "</span>";
        return line;
      }).join("\n");
    }
    var btn = document.createElement("button");
    btn.className = "copy"; btn.type = "button"; btn.textContent = "Copy";
    btn.addEventListener("click", function () {
      var text = (code.innerText || code.textContent);
      if (lang === "sh" || lang === "ps") {
        var cmds = text.split("\n").filter(function (l) { return /^\$ /.test(l); }).map(function (l) { return l.slice(2); });
        if (cmds.length) text = cmds.join("\n");
      }
      var done = function () { btn.textContent = "Copied"; btn.classList.add("done"); setTimeout(function () { btn.textContent = "Copy"; btn.classList.remove("done"); }, 1400); };
      if (navigator.clipboard) navigator.clipboard.writeText(text.trim()).then(done, function () {});
      else { var ta = document.createElement("textarea"); ta.value = text.trim(); document.body.appendChild(ta); ta.select(); try { document.execCommand("copy"); done(); } catch (e) { /* ignore */ } ta.remove(); }
    });
    pre.appendChild(btn);
    if (pre.hasAttribute("data-verify")) {
      var v = document.createElement("span");
      v.className = "verified"; v.textContent = "✓ verified";
      v.title = "This command and its output are checked against the real binary by site/tools/check.mjs";
      pre.appendChild(v);
    }
  });

  // ---------- tabs (remembers the chosen language across pages) ----------
  var pref = null;
  try { pref = localStorage.getItem("ifcnext-tab"); } catch (e) { /* ignore */ }
  document.querySelectorAll(".tabs").forEach(function (tabs) {
    var panels = tabs.querySelectorAll(":scope > .panel");
    var list = document.createElement("div");
    list.className = "tab-list"; list.setAttribute("role", "tablist");
    var buttons = [];
    panels.forEach(function (p, i) {
      var b = document.createElement("button");
      b.type = "button"; b.textContent = p.getAttribute("data-tab"); b.setAttribute("role", "tab");
      b.addEventListener("click", function () { show(i, true); });
      list.appendChild(b); buttons.push(b);
    });
    tabs.insertBefore(list, tabs.firstChild);
    function show(i, remember) {
      panels.forEach(function (p, j) { p.classList.toggle("on", i === j); buttons[j].classList.toggle("on", i === j); });
      if (remember) try { localStorage.setItem("ifcnext-tab", panels[i].getAttribute("data-tab")); } catch (e) { /* ignore */ }
    }
    var start = 0;
    panels.forEach(function (p, i) { if (p.getAttribute("data-tab") === pref) start = i; });
    show(start, false);
  });

  // ---------- search ----------
  var input = top.querySelector(".search input");
  var box = top.querySelector(".results");
  var sel = -1;
  function run(q) {
    var idx = window.IFCNEXT_SEARCH || [];
    q = q.trim().toLowerCase();
    if (!q) { box.classList.remove("open"); return; }
    var words = q.split(/\s+/);
    var hits = [];
    idx.forEach(function (d) {
      var t = (d.t || "").toLowerCase(), h = (d.h || "").toLowerCase(), x = (d.x || "").toLowerCase();
      var score = 0;
      for (var i = 0; i < words.length; i++) {
        var w = words[i], s = 0;
        if (h.indexOf(w) >= 0) s += 6;
        if (t.indexOf(w) >= 0) s += 4;
        if (x.indexOf(w) >= 0) s += 1;
        if (!s) return;
        score += s;
      }
      hits.push({ d: d, s: score });
    });
    hits.sort(function (a, b) { return b.s - a.s; });
    hits = hits.slice(0, 12);
    if (!hits.length) { box.innerHTML = '<div class="empty">No results for “' + esc(q) + "”</div>"; box.classList.add("open"); return; }
    var re = new RegExp("(" + words.map(function (w) { return w.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"); }).join("|") + ")", "gi");
    var mark = function (s) { return esc(s).replace(re, "<mark>$1</mark>"); };
    box.innerHTML = hits.map(function (r) {
      var d = r.d, x = d.x || "", i = x.toLowerCase().indexOf(words[0]);
      var snip = i >= 0 ? (i > 40 ? "…" : "") + x.slice(Math.max(0, i - 40), i + 100) + "…" : x.slice(0, 120);
      return '<a href="' + root + d.u + '"><div class="r-title">' + mark(d.h || d.t) + '</div><div class="r-path">' + esc(d.t) +
        "</div><div class=\"r-text\">" + mark(snip) + "</div></a>";
    }).join("");
    sel = -1;
    box.classList.add("open");
  }
  input.addEventListener("input", function () { run(input.value); });
  input.addEventListener("focus", function () { if (input.value) run(input.value); });
  input.addEventListener("keydown", function (e) {
    var items = box.querySelectorAll("a");
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      if (!items.length) return;
      sel = (sel + (e.key === "ArrowDown" ? 1 : -1) + items.length) % items.length;
      items.forEach(function (a, i) { a.classList.toggle("sel", i === sel); });
    } else if (e.key === "Enter") {
      var a = items[sel >= 0 ? sel : 0];
      if (a) location.href = a.href;
    } else if (e.key === "Escape") { box.classList.remove("open"); input.blur(); }
  });
  document.addEventListener("click", function (e) { if (!e.target.closest(".search")) box.classList.remove("open"); });
  document.addEventListener("keydown", function (e) {
    if (e.key === "/" && document.activeElement !== input && !/input|textarea/i.test(document.activeElement.tagName)) {
      e.preventDefault(); input.focus();
    }
  });
})();
