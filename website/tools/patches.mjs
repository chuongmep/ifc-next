// Migration only: what tools/convert.mjs adds to the converted pages (the live demos and the
// pages the old HTML site did not have). After the migration the MDX files are edited directly.
import { slugify } from "../src/plugins/slug.mjs";

/** Insert `add` at the end of the section whose heading has the id `id` (before the next "## "). */
const atEndOf = (id, add) => (md) => {
  const lines = md.split("\n");
  const at = lines.findIndex((l) => {
    const m = l.match(/^#{2,3} (.*?)(?:\s+\{#([\w-]+)\})?$/);
    return m && (m[2] || slugify(m[1].replace(/`/g, ""))) === id;
  });
  if (at < 0) throw new Error(`patch: no heading #${id}`);
  let end = lines.findIndex((l, i) => i > at && l.startsWith("## "));
  if (end < 0) end = lines.length;
  return [...lines.slice(0, end), "", ...add.split("\n"), "", ...lines.slice(end)].join("\n");
};
/** Insert `add` right after the first occurrence of `marker`. */
const after = (marker, add) => (md) => {
  const i = md.indexOf(marker);
  if (i < 0) throw new Error(`patch: marker not found: ${marker}`);
  return `${md.slice(0, i + marker.length)}\n\n${add}\n${md.slice(i + marker.length)}`;
};
const idOf = (lang, id) => (lang === "en" ? "" : ` {#${id}}`);

const T = {
  home: {
    en: ["Open a model right here", "This is the ifcnext engine itself, compiled to WebAssembly, reading an IFC file in your browser: no server, no conversion. Drag to orbit, scroll to zoom, click an element.", "apartment.ifc, a small IFC4 apartment, opened with @chuongmep/ifcnext-web"],
    vi: ["Mở một mô hình ngay tại đây", "Đây chính là engine ifcnext, được biên dịch sang WebAssembly, đọc một file IFC ngay trong trình duyệt của bạn: không cần máy chủ, không chuyển đổi. Kéo để xoay, cuộn để thu phóng, bấm vào một cấu kiện.", "apartment.ifc, một căn hộ IFC4 nhỏ, mở bằng @chuongmep/ifcnext-web"],
    zh: ["就在这里打开模型", "这就是 ifcnext 引擎本身，编译为 WebAssembly，在你的浏览器中读取 IFC 文件：无需服务器，无需转换。拖动旋转，滚轮缩放，点击构件。", "apartment.ifc，一个小型 IFC4 公寓，用 @chuongmep/ifcnext-web 打开"],
    ja: ["ここでモデルを開く", "ifcnext のエンジンそのものを WebAssembly にコンパイルし、ブラウザーの中で IFC ファイルを読み込んでいます。サーバーも変換も不要です。ドラッグで回転、スクロールでズーム、要素をクリックしてください。", "apartment.ifc（小さな IFC4 のアパート）を @chuongmep/ifcnext-web で表示"],
  },
  quickstart: {
    en: ["See it in 3D", "The same file, opened by the browser build of the engine. Click the wall or the slab to see its type and name:", "wall_opening.ifc: one wall with an opening, and a slab"],
    vi: ["Xem ở dạng 3D", "Cùng file đó, mở bằng bản engine chạy trong trình duyệt. Bấm vào tường hoặc sàn để xem loại và tên của nó:", "wall_opening.ifc: một bức tường có lỗ mở và một tấm sàn"],
    zh: ["以 3D 查看", "同一个文件，由浏览器版引擎打开。点击墙或楼板，查看它的类型和名称：", "wall_opening.ifc：一面带洞口的墙和一块楼板"],
    ja: ["3D で見る", "同じファイルを、ブラウザー版のエンジンで開いています。壁やスラブをクリックすると、その型と名前が表示されます：", "wall_opening.ifc：開口のある壁 1 枚とスラブ"],
  },
  viewer: {
    en: ["Try it", "The complete viewer, as `Viewer.create` makes it: toolbar, model tree, properties, sections. In the docs' own Markdown this is `<View3D tools>` ([Writing docs](writing-docs.html)).", "apartment.ifc in the full viewer"],
    vi: ["Dùng thử", "Viewer đầy đủ, đúng như `Viewer.create` tạo ra: thanh công cụ, cây mô hình, thuộc tính, mặt cắt. Trong Markdown của tài liệu, đây là `<View3D tools>` ([Viết tài liệu](writing-docs.html)).", "apartment.ifc trong viewer đầy đủ"],
    zh: ["试一试", "完整的查看器，与 `Viewer.create` 创建的一样：工具栏、模型树、属性、剖切。在文档自己的 Markdown 中，它就是 `<View3D tools>`（[编写文档](writing-docs.html)）。", "完整查看器中的 apartment.ifc"],
    ja: ["試してみる", "`Viewer.create` が作るのと同じ完全なビューアーです。ツールバー、モデルツリー、プロパティ、断面。ドキュメントの Markdown では `<View3D tools>` と書きます（[ドキュメントの書き方](writing-docs.html)）。", "完全なビューアーで開いた apartment.ifc"],
  },
};

const home = (lang) => {
  const [h, sub, cap] = T.home[lang];
  return `<section class="section demo">\n\n## ${h}${idOf(lang, "open-a-model-right-here")}\n\n<p class="sub">${sub}</p>\n\n` +
    `<View3D src="/samples/apartment.ifc" height="480" caption="${cap}" />\n\n</section>`;
};
const quickstart = (lang) => {
  const [h, text, cap] = T.quickstart[lang];
  return `### ${h}${idOf(lang, "see-it-in-3d")}\n\n${text}\n\n<View3D src="/samples/wall_opening.ifc" height="360" caption="${cap}" />`;
};
const viewer = (lang) => {
  const [h, text, cap] = T.viewer[lang];
  return `### ${h}${idOf(lang, "try-it")}\n\n${text}\n\n<View3D src="/samples/apartment.ifc" height="520" tools caption="${cap}" />`;
};

export const PATCHES = ["en", "vi", "zh", "ja"].flatMap((lang) => [
  { page: "index", lang, apply: after("</section>", home(lang)) },
  { page: "quickstart", lang, apply: atEndOf("2-look-inside-a-model", quickstart(lang)) },
  { page: "web-viewer", lang, apply: atEndOf("quick-start", viewer(lang)) },
]);

/** Sidebar entries the old site did not have: [section, page, English title, translated titles]. */
export const NAV_ADD = [["Project", "writing-docs", "Writing docs", { vi: "Viết tài liệu", zh: "编写文档", ja: "ドキュメントの書き方" }]];
