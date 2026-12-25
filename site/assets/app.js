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
    ["Use ifcnext", [
      ["parse", "Parse: open and inspect", "new"],
      ["querying", "Query: filter, group, units"],
      ["geometry", "Geometry: export meshes"],
      ["convert", "Convert: tables, schedules, 3D", "new"],
      ["validate", "Validate: check data with rules", "new"],
      ["create-ifc", "Write: create IFC files"],
      ["edit-ifc", "Write: edit IFC files"],
      ["python-data", "Data analysis in Python", "new"],
    ]],
    ["Guides", [
      ["large-models", "Large models (100+ GB)"],
      ["cloud-storage", "Read from S3, Azure, HTTP"],
      ["web-viewer", "Web viewer & UI framework"],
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
      ["build-from-source", "Build from source"],
      ["releasing", "CI/CD & releasing", "new"],
    ]],
  ];
  var PAGES = [];
  // ---------- languages: site/<lang>/ holds the translated pages (site/tools/i18n.mjs) ----------
  var LANGS = [["en", "English", "EN"], ["vi", "Tiếng Việt", "VI"], ["zh", "中文", "中文"], ["ja", "日本語", "日本語"]];
  var L10N = {
    vi: {
      ui: { docs: "Tài liệu", selfhost: "Tự host", benchmarks: "Hiệu năng", roadmap: "Lộ trình", search: "Tìm trong tài liệu",
        github: "Mã nguồn trên GitHub", youtube: "Kênh YouTube của ifcnext", theme: "Đổi giao diện sáng/tối", menu: "Menu", prev: "← Trang trước", next: "Trang sau →",
        toc: "Trong trang này", copy: "Sao chép", copied: "Đã chép", noresults: "Không có kết quả cho", lang: "Ngôn ngữ",
        new: "mới", beta: "beta", draft: "nháp" },
      sections: { "Get started": "Bắt đầu", "Use ifcnext": "Dùng ifcnext", "Guides": "Hướng dẫn", "Reference": "Tham chiếu",
        "Integrations": "Tích hợp", "Servers": "Máy chủ", "SDK guides": "Hướng dẫn SDK", "Project": "Dự án" },
      pages: { introduction: "Giới thiệu", quickstart: "Bắt đầu nhanh", installation: "Cài đặt", concepts: "Khái niệm cốt lõi",
        parse: "Đọc: mở và xem model", querying: "Truy vấn: lọc, nhóm, đơn vị", geometry: "Hình học: xuất mesh", convert: "Chuyển đổi: bảng, tiến độ, 3D", validate: "Kiểm tra: dữ liệu theo quy tắc",
        "create-ifc": "Ghi: tạo file IFC", "edit-ifc": "Ghi: sửa file IFC", "python-data": "Phân tích dữ liệu bằng Python",
        "large-models": "Model lớn (100+ GB)", "cloud-storage": "Đọc từ S3, Azure, HTTP", "web-viewer": "Web viewer & UI framework",
        agents: "AI agent & tự động hoá", recipes: "Công thức mẫu", cli: "Tham chiếu CLI", "c-abi": "C ABI & các thao tác",
        errors: "Lỗi & mã thoát", logging: "Log & báo lỗi", bindings: "Binding cho các ngôn ngữ", "ifc-export": "Xuất IFC từ mọi ứng dụng",
        "self-hosting": "Tự host", "http-api": "HTTP API", mcp: "MCP server cho AI agent", architecture: "Kiến trúc",
        benchmarks: "Đo hiệu năng", "geometry-fixes": "Sửa lỗi hình học", roadmap: "Lộ trình & giới hạn", faq: "Hỏi đáp & xử lý sự cố",
        contributing: "Đóng góp", "build-from-source": "Build từ mã nguồn", releasing: "CI/CD & phát hành" }
    },
    zh: {
      ui: { docs: "文档", selfhost: "自托管", benchmarks: "性能测试", roadmap: "路线图", search: "搜索文档",
        github: "GitHub 上的源代码", youtube: "ifcnext 的 YouTube 频道", theme: "切换深色模式", menu: "菜单", prev: "← 上一页", next: "下一页 →",
        toc: "本页内容", copy: "复制", copied: "已复制", noresults: "没有找到结果：", lang: "语言",
        new: "新", beta: "测试版", draft: "草稿" },
      sections: { "Get started": "入门", "Use ifcnext": "使用 ifcnext", "Guides": "指南", "Reference": "参考",
        "Integrations": "集成", "Servers": "服务器", "SDK guides": "SDK 指南", "Project": "项目" },
      pages: { introduction: "简介", quickstart: "快速开始", installation: "安装", concepts: "核心概念",
        parse: "解析：打开并查看模型", querying: "查询：筛选、分组、单位", geometry: "几何：导出网格", convert: "转换：表格、进度计划、3D", validate: "校验：按规则检查数据",
        "create-ifc": "写入：创建 IFC 文件", "edit-ifc": "写入：编辑 IFC 文件", "python-data": "用 Python 做数据分析",
        "large-models": "大型模型（100+ GB）", "cloud-storage": "从 S3、Azure、HTTP 读取", "web-viewer": "Web 查看器与 UI 框架",
        agents: "AI 智能体与自动化", recipes: "实用示例", cli: "CLI 参考", "c-abi": "C ABI 与操作",
        errors: "错误与退出码", logging: "日志与错误报告", bindings: "语言绑定", "ifc-export": "从任意应用导出 IFC",
        "self-hosting": "自托管", "http-api": "HTTP API", mcp: "面向 AI 智能体的 MCP 服务器", architecture: "架构",
        benchmarks: "性能测试", "geometry-fixes": "几何修复", roadmap: "路线图与限制", faq: "常见问题与故障排除",
        contributing: "参与贡献", "build-from-source": "从源码构建", releasing: "CI/CD 与发布" }
    },
    ja: {
      ui: { docs: "ドキュメント", selfhost: "セルフホスト", benchmarks: "ベンチマーク", roadmap: "ロードマップ", search: "ドキュメントを検索",
        github: "GitHub のソースコード", youtube: "ifcnext の YouTube チャンネル", theme: "ダークモードの切り替え", menu: "メニュー", prev: "← 前へ", next: "次へ →",
        toc: "このページの内容", copy: "コピー", copied: "コピーしました", noresults: "該当する結果がありません：", lang: "言語",
        new: "新着", beta: "ベータ", draft: "ドラフト" },
      sections: { "Get started": "はじめに", "Use ifcnext": "ifcnext を使う", "Guides": "ガイド", "Reference": "リファレンス",
        "Integrations": "連携", "Servers": "サーバー", "SDK guides": "SDK ガイド", "Project": "プロジェクト" },
      pages: { introduction: "概要", quickstart: "クイックスタート", installation: "インストール", concepts: "基本概念",
        parse: "読み込み：モデルを開いて確認する", querying: "クエリ：フィルター、グループ化、単位", geometry: "ジオメトリ：メッシュの書き出し", convert: "変換：表、工程表、3D", validate: "検証：ルールでデータを確認",
        "create-ifc": "書き込み：IFC ファイルの作成", "edit-ifc": "書き込み：IFC ファイルの編集", "python-data": "Python でデータ分析",
        "large-models": "大規模モデル（100 GB 以上）", "cloud-storage": "S3・Azure・HTTP から読み込む", "web-viewer": "Web ビューアーと UI フレームワーク",
        agents: "AI エージェントと自動化", recipes: "レシピ集", cli: "CLI リファレンス", "c-abi": "C ABI と操作",
        errors: "エラーと終了コード", logging: "ログとバグ報告", bindings: "言語バインディング", "ifc-export": "あらゆるアプリから IFC を書き出す",
        "self-hosting": "セルフホスト", "http-api": "HTTP API", mcp: "AI エージェント向け MCP サーバー", architecture: "アーキテクチャ",
        benchmarks: "ベンチマーク", "geometry-fixes": "ジオメトリの修正", roadmap: "ロードマップと制限", faq: "FAQ とトラブルシューティング",
        contributing: "コントリビュート", "build-from-source": "ソースからビルド", releasing: "CI/CD とリリース" }
    }
  };
  var LANG = (document.documentElement.getAttribute("lang") || "en").slice(0, 2);
  if (!L10N[LANG]) LANG = "en";
  var T = L10N[LANG] || { ui: {}, sections: {}, pages: {} };
  var ui = function (key, en) { return T.ui[key] || en; };
  var langPrefix = LANG === "en" ? "" : LANG + "/";
  NAV.forEach(function (s) { s[1].forEach(function (p) { PAGES.push({ slug: p[0], title: T.pages[p[0]] || p[1], tag: p[2], section: T.sections[s[0]] || s[0] }); }); });
  window.IFCNEXT_NAV = NAV;

  // The source repository (top-bar GitHub button). Change it here only.
  var REPO = "https://github.com/chuongmep/ifc-next";
  window.IFCNEXT_REPO = REPO;
  // The YouTube channel (top-bar YouTube button).
  var YOUTUBE = "https://www.youtube.com/@ifcnext";

  var body = document.body;
  var root = body.getAttribute("data-root") || "";
  var current = body.getAttribute("data-page") || "";
  var isDocs = body.classList.contains("docs");
  var docHref = function (slug) { return root + langPrefix + "docs/" + slug + ".html"; };

  // ---------- theme ----------
  var saved = null;
  try { saved = localStorage.getItem("ifcnext-theme"); } catch (e) { /* file:// in some browsers */ }
  // Dark is the site's look; the button switches to light and remembers it.
  document.documentElement.setAttribute("data-theme", saved || "dark");

  var ICON = {
    search: '<svg class="icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><circle cx="11" cy="11" r="7"/><path d="m20 20-3.5-3.5"/></svg>',
    moon: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M21 12.8A9 9 0 1 1 11.2 3a7 7 0 0 0 9.8 9.8z"/></svg>',
    github: '<svg viewBox="0 0 16 16" fill="currentColor" aria-hidden="true"><path d="M8 0C3.58 0 0 3.58 0 8c0 3.54 2.29 6.53 5.47 7.59.4.07.55-.17.55-.38 0-.19-.01-.82-.01-1.49-2.01.37-2.53-.49-2.69-.94-.09-.23-.48-.94-.82-1.13-.28-.15-.68-.52-.01-.53.63-.01 1.08.58 1.23.82.72 1.21 1.87.87 2.33.66.07-.52.28-.87.51-1.07-1.78-.2-3.64-.89-3.64-3.95 0-.87.31-1.59.82-2.15-.08-.2-.36-1.02.08-2.12 0 0 .67-.21 2.2.82.64-.18 1.32-.27 2-.27.68 0 1.36.09 2 .27 1.53-1.04 2.2-.82 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.27.82 2.15 0 3.07-1.87 3.75-3.65 3.95.29.25.54.73.54 1.48 0 1.07-.01 1.93-.01 2.2 0 .21.15.46.55.38A8.013 8.013 0 0 0 16 8c0-4.42-3.58-8-8-8z"/></svg>',
    youtube: '<svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M23.5 6.2a3 3 0 0 0-2.1-2.1C19.5 3.6 12 3.6 12 3.6s-7.5 0-9.4.5A3 3 0 0 0 .5 6.2 31.4 31.4 0 0 0 0 12a31.4 31.4 0 0 0 .5 5.8 3 3 0 0 0 2.1 2.1c1.9.5 9.4.5 9.4.5s7.5 0 9.4-.5a3 3 0 0 0 2.1-2.1A31.4 31.4 0 0 0 24 12a31.4 31.4 0 0 0-.5-5.8zM9.6 15.6V8.4l6.2 3.6-6.2 3.6z"/></svg>',
    menu: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M4 6h16M4 12h16M4 18h16"/></svg>',
  };

  // ---------- top bar ----------
  var top = document.createElement("header");
  top.className = "topbar";
  top.innerHTML =
    (isDocs ? '<button class="iconbtn menu-btn" aria-label="' + ui("menu", "Menu") + '">' + ICON.menu + "</button>" : "") +
    '<a class="logo" href="' + root + langPrefix + 'index.html"><img class="logo-mark" src="' + root + 'assets/logo.svg" alt="">' + "ifcnext <small>v0.7.0</small></a>" +
    '<nav class="topnav">' +
    '<a href="' + docHref("introduction") + '"' + (isDocs ? ' class="active"' : "") + ">" + ui("docs", "Docs") + "</a>" +
    '<a href="' + docHref("cli") + '">CLI</a>' +
    '<a href="' + docHref("bindings") + '">SDK</a>' +
    '<a href="' + docHref("http-api") + '">API</a>' +
    '<a href="' + docHref("mcp") + '">MCP</a>' +
    '<a href="' + docHref("self-hosting") + '">' + ui("selfhost", "Self-host") + '</a>' +
    '<a href="' + docHref("benchmarks") + '">' + ui("benchmarks", "Benchmarks") + '</a>' +
    '<a href="' + docHref("roadmap") + '">' + ui("roadmap", "Roadmap") + '</a>' +
    "</nav><span class=\"spacer\"></span>" +
    '<div class="search">' + ICON.search +
    '<input type="search" placeholder="' + ui("search", "Search docs") + '" aria-label="' + ui("search", "Search docs") + '" autocomplete="off">' +
    '<span class="hint"><kbd>/</kbd></span><div class="results" role="listbox"></div></div>' +
    '<a class="iconbtn github" href="' + REPO + '" target="_blank" rel="noopener" aria-label="' + ui("github", "Source code on GitHub") + '" title="' + ui("github", "Source code on GitHub") + '">' + ICON.github + "</a>" +
    '<a class="iconbtn youtube" href="' + YOUTUBE + '" target="_blank" rel="noopener" aria-label="' + ui("youtube", "ifcnext on YouTube") + '" title="' + ui("youtube", "ifcnext on YouTube") + '">' + ICON.youtube + "</a>" +
    '<select class="lang" aria-label="' + ui("lang", "Language") + '" title="' + ui("lang", "Language") + '">' +
    LANGS.map(function (l) { return '<option value="' + l[0] + '"' + (l[0] === LANG ? " selected" : "") + ">" + l[1] + "</option>"; }).join("") + "</select>" +
    '<button class="iconbtn theme" aria-label="' + ui("theme", "Toggle dark mode") + '" title="' + ui("theme", "Toggle dark mode") + '">' + ICON.moon + "</button>";
  body.insertBefore(top, body.firstChild);

  top.querySelector(".theme").addEventListener("click", function () {
    var next = document.documentElement.getAttribute("data-theme") === "dark" ? "light" : "dark";
    document.documentElement.setAttribute("data-theme", next);
    try { localStorage.setItem("ifcnext-theme", next); } catch (e) { /* ignore */ }
  });
  // the same page in another language (same anchor); short names on phones
  var langSel = top.querySelector(".lang");
  if (window.matchMedia) {
    var narrow = window.matchMedia("(max-width: 520px)");
    var names = function () { LANGS.forEach(function (l, i) { langSel.options[i].textContent = narrow.matches ? l[2] : l[1]; }); };
    names();
    if (narrow.addEventListener) narrow.addEventListener("change", names);
  }
  langSel.addEventListener("change", function (e) {
    var l = e.target.value, pre = l === "en" ? "" : l + "/";
    location.href = root + pre + (isDocs && current ? "docs/" + current + ".html" : "index.html") + location.hash;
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
      html += "<h4>" + (T.sections[s[0]] || s[0]) + "</h4>";
      s[1].forEach(function (p) {
        html += '<a href="' + docHref(p[0]) + '"' + (p[0] === current ? ' class="active" aria-current="page"' : "") + ">" +
          (T.pages[p[0]] || p[1]) + (p[2] ? ' <span class="tag ' + p[2] + '">' + ui(p[2], p[2]) + "</span>" : "") + "</a>";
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
      crumb.textContent = ui("docs", "Docs") + " / " + PAGES[idx].section;
      main.insertBefore(crumb, main.firstChild);
      var pager = document.createElement("div");
      pager.className = "pager";
      var prev = PAGES[idx - 1], next = PAGES[idx + 1];
      pager.innerHTML =
        (prev ? '<a class="prev" href="' + docHref(prev.slug) + '"><small>' + ui("prev", "← Previous") + '</small>' + prev.title + "</a>" : "") +
        (next ? '<a class="next" href="' + docHref(next.slug) + '"><small>' + ui("next", "Next →") + '</small>' + next.title + "</a>" : "");
      main.appendChild(pager);
    }

    // heading anchors + toc
    var heads = main.querySelectorAll("h2, h3");
    var tocHtml = heads.length ? "<h5>" + ui("toc", "On this page") + "</h5>" : "";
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

  // ---------- code: syntax highlighting, copy ----------
  // A small tokenizer per language: no library, works from disk. Classes: c comment, s string,
  // k keyword, l literal, n number, f function or command, t type, v variable, a flag / key / attribute,
  // p shell prompt, o program output.
  var KW = {
    rs: "as async await break const continue crate dyn else enum extern fn for if impl in let loop match mod move mut pub ref return self Self static struct super trait type unsafe use where while",
    c: "auto break case char const continue default do double else enum extern float for goto if inline int long return short signed sizeof static struct switch typedef union unsigned void volatile while size_t bool",
    cpp: "auto break case catch char class const constexpr continue default delete do double else enum explicit extern float for if inline int long namespace new noexcept nullptr operator override private protected public return short signed sizeof static struct switch template this throw try typedef typename union unsigned using virtual void volatile while bool size_t",
    py: "and as assert async await break class continue def del elif else except finally for from global if import in is lambda nonlocal not or pass raise return try while with yield",
    js: "as async await break case catch class const continue default delete do else enum export extends finally for from function if implements import in instanceof interface let new of return static super switch this throw try type typeof var void while yield",
    cs: "abstract as async await base bool break case catch class const continue decimal default do double else enum false finally float for foreach get if in init int interface internal is long namespace new object out override params private protected public readonly record ref return sealed set static string struct switch this throw try using var virtual void while",
    java: "abstract boolean break byte case catch char class continue default do double else enum extends final finally float for if implements import instanceof int interface long new package private protected public return short static super switch this throw throws try var void while",
    kt: "as break by catch class companion continue data do else enum for fun if import in interface internal is object open override package private protected public return sealed suspend this throw try typealias val var when while",
    go: "break case chan const continue default defer else fallthrough for func go goto if import interface map package range return select struct switch type var",
    swift: "as break case catch class continue default defer do else enum extension fileprivate for func guard if import in init inout internal let private protocol public return self static struct switch throw throws try var where while",
    rb: "begin break case class def do else elsif end ensure for if in module next require require_relative rescue return self then unless until when while yield",
    php: "abstract as break case catch class const continue declare default do echo else elseif extends final fn for foreach function if implements include interface namespace new private protected public readonly require require_once return static switch throw trait try use while",
    sh: "case do done elif else esac export fi for function if in local then until while",
    ps: "begin break catch continue do else elseif end exit filter finally for foreach function if in param process return switch throw trap try until while"
  };
  var LIT = "true false null nil None True False undefined NULL nullptr";
  var ALIAS = { rust: "rs", h: "c", "c++": "cpp", python: "py", ts: "js", javascript: "js", typescript: "js", csharp: "cs",
    kotlin: "kt", ruby: "rb", ps1: "ps", powershell: "ps", bash: "sh", shell: "sh", html: "xml" };
  var SLASH = { rs: 1, c: 1, cpp: 1, js: 1, cs: 1, java: 1, kt: 1, go: 1, swift: 1, php: 1, css: 1 };
  var HASH = { py: 1, rb: 1, php: 1, sh: 1, ps: 1, toml: 1 };
  var sets = {};
  function words(s) { var o = {}; s.split(" ").forEach(function (w) { o[w] = 1; }); return o; }
  function esc(s) { return s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;"); }
  function span(cls, s) { return cls ? '<span class="' + cls + '">' + esc(s) + "</span>" : esc(s); }
  var lits = words(LIT);

  // Ordered patterns, tried at each position (sticky regexes).
  function rules(lang) {
    var r = [];
    if (lang === "xml") return [
      [/<!--[\s\S]*?-->/y, "c"], [/<\/?[\w:.-]+/y, "k"], [/\/?>/y, "k"],
      [/[\w:.-]+(?=\s*=)/y, "a"], [/"[^"]*"|'[^']*'/y, "s"], [/[^<>"'\w]+|\w+/y, ""]];
    if (lang === "json") return [
      [/"(?:\\.|[^"\\])*"(?=\s*:)/y, "a"], [/"(?:\\.|[^"\\])*"/y, "s"],
      [/-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?/y, "n"], [/\b(?:true|false|null)\b/y, "l"], [/[^"\d\-tfn]+|./y, ""]];
    if (SLASH[lang]) r.push([/\/\*[\s\S]*?\*\//y, "c"]);
    if (SLASH[lang] && lang !== "css") r.push([/\/\/.*/y, "c"]);
    if (HASH[lang]) r.push([/#.*/y, "c"]);
    if (lang === "c" || lang === "cpp") r.push([/^[ \t]*#\s*\w+(?:[ \t]*<[^>\n]*>)?/my, "k"]);
    if (lang === "rs") r.push([/#!?\[[^\]\n]*\]/y, "t"]);
    if (lang === "toml") r.push([/^\s*\[[^\]\n]*\]/my, "t"], [/^\s*[\w.-]+(?=\s*=)/my, "a"]);
    if (lang === "css") r.push([/[\w-]+(?=\s*:[^:])/y, "a"], [/[.#]?[\w-]+(?=[^{};]*\{)/y, "t"]);
    if (lang === "py") r.push([/[rbfuRBFU]{0,2}("""|''')[\s\S]*?\1/y, "s"]);
    if (lang === "js" || lang === "go" || lang === "kt") r.push([/`[^`]*`/y, "s"]);
    if (lang === "swift" || lang === "kt" || lang === "java" || lang === "cs") r.push([/"""[\s\S]*?"""/y, "s"]);
    r.push([/(?:[rbfuRBFU]{1,2}(?=["'])|[@$]{1,2}(?="))?"(?:\\.|[^"\\\n])*"/y, "s"]);
    if (lang !== "rs" && lang !== "css") r.push([/'(?:\\.|[^'\\\n])*'/y, "s"]);
    else r.push([/'(?:\\.|[^'\\\n])'/y, "s"]);
    if (lang === "php" || lang === "rb") r.push([/[$@]{1,2}\w+/y, "v"]);
    if (lang === "rb") r.push([/:\w+/y, "l"]);
    r.push([/\b(?:0[xX][\da-fA-F_]+|\d[\d_]*(?:\.\d[\d_]*)?(?:[eE][+-]?\d+)?)\w*/y, "n"]);
    r.push([/@\w+/y, "t"]);
    r.push([/[A-Za-z_]\w*/y, "w"]);
    r.push([/[^\w"'`#\/@$]+|./y, ""]);
    return r;
  }

  function hlCode(text, lang) {
    var r = rules(lang), kw = sets[lang] || (sets[lang] = words(KW[lang] || "")), out = "", i = 0;
    while (i < text.length) {
      for (var j = 0; j < r.length; j++) {
        var re = r[j][0]; re.lastIndex = i;
        var m = re.exec(text);
        if (!m || !m[0]) continue;
        var cls = r[j][1], s = m[0];
        if (cls === "w") {
          var next = text.slice(i + s.length).match(/^\s*(\(|!\(|<[\w, ]*>\()/);
          cls = kw[s] ? "k" : lits[s] ? "l" : next ? "f" : /^[A-Z]/.test(s) && lang !== "css" ? "t" : "";
        }
        out += span(cls, s); i += s.length; break;
      }
      if (j === r.length) { out += esc(text[i]); i++; }
    }
    return out;
  }

  // One shell line: the first word of each command is a command, -x / --x are flags.
  function hlShellLine(line, lang) {
    var kw = sets[lang] || (sets[lang] = words(KW[lang])), out = "", i = 0, cmd = true, m;
    while (i < line.length) {
      var rest = line.slice(i), prev = i ? line[i - 1] : " ";
      if (/\s/.test(rest[0])) { m = rest.match(/^\s+/); out += m[0]; i += m[0].length; continue; }
      if (rest[0] === "#" && /\s/.test(prev)) { out += span("c", rest); break; }
      if ((m = rest.match(/^"(?:\\.|`.|[^"\\`])*"?|^'[^']*'?/))) { out += span("s", m[0]); i += m[0].length; cmd = false; continue; }
      if ((m = rest.match(/^\$(?:\{[^}]*\}|[\w:?]+)/))) { out += span("v", m[0]); i += m[0].length; cmd = false; continue; }
      if ((m = rest.match(/^(?:\|\||&&|[|;&(){}]|\$\()/))) { out += esc(m[0]); i += m[0].length; cmd = m[0] !== ")" && m[0] !== "}"; continue; }
      if (/\s/.test(prev) && (m = rest.match(/^--?[A-Za-z][\w-]*(?:=)?/))) { out += span("a", m[0]); i += m[0].length; continue; }
      m = rest.match(/^[^\s|;&(){}"'$]+/) || [rest[0]];
      var w = m[0], cls = "";
      if (kw[w.toLowerCase()]) cls = "k";
      else if (cmd || (lang === "ps" && /^[A-Z][a-z]+-[A-Z]\w+$/.test(w))) { cls = "f"; cmd = false; }
      else if (/^\d+(?:\.\d+)*$/.test(w)) cls = "n";
      else if (lits[w] || /^\$(true|false|null)$/i.test(w)) cls = "l";
      out += span(cls, w); i += w.length;
    }
    return out;
  }

  function hlShell(text, lang, verify) {
    var lines = text.split("\n"), prompt = lines.some(function (l) { return /^\$ /.test(l); }), cont = false;
    return lines.map(function (line) {
      var html;
      if (!cont && /^\s*#/.test(line)) return span("c", line);
      if (/^\$ /.test(line)) { html = '<span class="p">$ </span>' + hlShellLine(line.slice(2), lang); }
      else if (!cont && (prompt || verify)) return line ? span("o", line) : "";
      else html = hlShellLine(line, lang);
      cont = /[\\`|]\s*$/.test(line);
      return html;
    }).join("\n");
  }

  document.querySelectorAll("pre").forEach(function (pre) {
    var code = pre.querySelector("code") || pre;
    var lang = (pre.getAttribute("data-lang") || "").toLowerCase();
    lang = ALIAS[lang] || lang;
    var text = code.textContent;
    if (lang === "sh" || lang === "ps") code.innerHTML = hlShell(text, lang, pre.hasAttribute("data-verify"));
    else if (KW[lang] || lang === "json" || lang === "xml" || lang === "toml" || lang === "css") code.innerHTML = hlCode(text, lang);
    var btn = document.createElement("button");
    btn.className = "copy"; btn.type = "button"; btn.textContent = ui("copy", "Copy");
    btn.addEventListener("click", function () {
      var text = (code.innerText || code.textContent);
      if (lang === "sh" || lang === "ps") {
        var cmds = text.split("\n").filter(function (l) { return /^\$ /.test(l); }).map(function (l) { return l.slice(2); });
        if (cmds.length) text = cmds.join("\n");
      }
      var done = function () { btn.textContent = ui("copied", "Copied"); btn.classList.add("done"); setTimeout(function () { btn.textContent = ui("copy", "Copy"); btn.classList.remove("done"); }, 1400); };
      if (navigator.clipboard) navigator.clipboard.writeText(text.trim()).then(done, function () {});
      else { var ta = document.createElement("textarea"); ta.value = text.trim(); document.body.appendChild(ta); ta.select(); try { document.execCommand("copy"); done(); } catch (e) { /* ignore */ } ta.remove(); }
    });
    pre.appendChild(btn);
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
    if (!hits.length) { box.innerHTML = '<div class="empty">' + ui("noresults", "No results for") + ' “' + esc(q) + "”</div>"; box.classList.add("open"); return; }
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
