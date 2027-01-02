// Site-wide data: languages, the sidebar (src/data/nav.json) and the interface texts
// (src/data/i18n.json, plus a few texts the new layout added).
import navData from "../data/nav.json";
import i18n from "../data/i18n.json";

export const VERSION = "0.10.1";
export const REPO = "https://github.com/chuongmep/ifc-next";
export const LANGS = [
  { code: "en", name: "English", short: "EN" },
  { code: "vi", name: "Tiếng Việt", short: "VI" },
  { code: "zh", name: "中文", short: "中文" },
  { code: "ja", name: "日本語", short: "日本語" },
] as const;
export type Lang = (typeof LANGS)[number]["code"];

type Texts = { ui: Record<string, string>; sections: Record<string, string>; pages: Record<string, string> };
const L10N = i18n as Record<string, Texts>;

const UI_EN: Record<string, string> = {
  skip: "Skip to content",
  tested: "Tested",
  viewer: "Viewer",
  mainNav: "Main",
  pages: "Pages",
  source: "Source",
  project: "Project",
  releases: "Releases",
  writeDocs: "Writing docs",
  toolkit: "Open-source IFC toolkit",
  independent: "An independent Rust implementation, not affiliated with IfcOpenShell.",
  load3d: "Load 3D view",
  hint3d: "Drag to orbit · click an element",
  open3d: "Open your .ifc",
  openTitle: "Open your own .ifc file (it stays on your computer)",
  fit3d: "Fit the model",
  download3d: "Download the IFC file",
  opening: "Opening",
  openError: "Could not open",
  viewError: "Could not load the 3D view",

  docs: "Docs", selfhost: "Self-host", benchmarks: "Benchmarks", roadmap: "Roadmap", search: "Search docs",
  github: "Source code on GitHub", theme: "Toggle dark mode", menu: "Menu", prev: "Previous", next: "Next",
  toc: "On this page", copy: "Copy", copied: "Copied", noresults: "No results for", lang: "Language",
  new: "new", beta: "beta", draft: "draft", edit: "Edit this page", updated: "Updated", close: "Close",
  home: "Home", untranslated: "This page is not translated yet: it is shown in English.", stale: "This translation is older than the English page.", english: "Read it in English",
  videoPlay: "Play video", view3dZoom: "Hold {key} and scroll to zoom",
};
// texts the old site did not have
const UI_MORE: Record<string, Record<string, string>> = {
  vi: { untranslated: "Trang này chưa được dịch: đang hiển thị bản tiếng Anh.", edit: "Sửa trang này", updated: "Cập nhật", close: "Đóng", home: "Trang chủ",
    stale: "Bản dịch này cũ hơn trang tiếng Anh.", english: "Đọc bản tiếng Anh",
    videoPlay: "Phát video", videoEnglish: "Tiếng Anh, có phụ đề", view3dZoom: "Giữ {key} và cuộn để thu phóng" },
  zh: { untranslated: "此页尚未翻译，显示的是英文版。", edit: "编辑此页", updated: "更新于", close: "关闭", home: "首页", stale: "此译文早于英文页面。", english: "阅读英文版",
    videoPlay: "播放视频", videoEnglish: "英语，有字幕", view3dZoom: "按住 {key} 并滚动即可缩放" },
  ja: { untranslated: "このページはまだ翻訳されていません。英語版を表示しています。", edit: "このページを編集", updated: "更新日", close: "閉じる", home: "ホーム",
    stale: "この翻訳は英語のページより古い版です。", english: "英語版を読む",
    videoPlay: "動画を再生", videoEnglish: "英語、字幕あり", view3dZoom: "{key} を押しながらスクロールするとズーム" },
};

/** A text of the interface in `lang` (English when missing). Arrows are added by the layout. */
export function t(lang: string, key: string): string {
  const v = UI_MORE[lang]?.[key] ?? L10N[lang]?.ui?.[key] ?? UI_EN[key] ?? key;
  return v.replace(/^← |\s→$/g, "");
}

export type NavPage = { slug: string; title: string; tag?: string; section: string };
export type NavSection = { section: string; title: string; pages: NavPage[] };

/** The sidebar in `lang`. */
export function nav(lang: string): NavSection[] {
  const tr = L10N[lang];
  return (navData as { section: string; pages: { slug: string; title: string; tag?: string }[] }[]).map((s) => {
    const title = tr?.sections?.[s.section] ?? s.section;
    return { section: s.section, title, pages: s.pages.map((p) => ({ ...p, title: tr?.pages?.[p.slug] ?? p.title, section: title })) };
  });
}
export const pagesInOrder = (lang: string): NavPage[] => nav(lang).flatMap((s) => s.pages);

/** The language of a page, from its address ("/vi/docs/x.html" is "vi"). */
export const langOf = (path: string): Lang => LANGS.find((l) => path.startsWith(`/${l.code}/`))?.code ?? "en";

/** URL of a page: "/docs/x.html", "/vi/docs/x.html", "/index.html" is "/" (and "/vi/"). */
export function href(lang: string, slug: string): string {
  const pre = lang === "en" ? "" : `/${lang}`;
  return slug === "index" ? `${pre}/` : `${pre}/docs/${slug}.html`;
}
