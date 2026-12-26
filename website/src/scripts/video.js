// The browser side of <Video>: a click on the picture puts the YouTube player in its place.

/** The player's address: no cookies before it plays, texts and captions in the page's language. */
export function playerUrl(id, lang) {
  const query = new URLSearchParams({ autoplay: "1", rel: "0", hl: lang });
  if (lang !== "en") { query.set("cc_load_policy", "1"); query.set("cc_lang_pref", lang); }
  return `https://www.youtube-nocookie.com/embed/${id}?${query}`;
}

function play(figure, stage) {
  const { video, title, lang } = figure.dataset;
  const frame = document.createElement("iframe");
  frame.className = "video-stage";
  frame.src = playerUrl(video, lang);
  frame.title = title;
  frame.allow = "autoplay; encrypted-media; fullscreen; picture-in-picture";
  frame.allowFullscreen = true;
  frame.referrerPolicy = "strict-origin-when-cross-origin"; // YouTube refuses to play without it
  stage.replaceWith(frame);
  frame.focus();
}

export function mountVideos() {
  for (const figure of document.querySelectorAll("figure.video")) {
    const stage = figure.querySelector("a.video-stage");
    stage?.addEventListener("click", (e) => {
      if (e.ctrlKey || e.metaKey || e.shiftKey) return; // the reader wants YouTube in a new tab
      e.preventDefault();
      play(figure, stage);
    });
  }
}
