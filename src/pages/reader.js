// The article this tab was opened from, without the page around it.
//
// The extraction ran in the page that had the document; this only lays it out, and
// `article_get` hands over what it produced. It is a command rather than a url because a
// data url is refused by the webview and an article does not fit in a hash.
import { setLanguage, t } from "../i18n.js";

const { invoke } = window.__TAURI__.core;

const title = document.getElementById("title");
const byline = document.getElementById("byline");
const body = document.getElementById("body");
const src = document.getElementById("src");

// The tags an article is made of. The page that answered decides what the markup is, so the
// markup is rebuilt node by node from this list instead of being inserted: a tag that is
// not here never reaches the document, and neither does an attribute that is not in
// ATTRS - `style`, `onclick` and everything else a page adds are simply not copied. The
// content security policy stops scripts, but it allows inline styles, remote images and
// media, which is more than an article needs.
const TAGS = new Set([
  "p", "br", "hr",
  "h1", "h2", "h3", "h4", "h5", "h6",
  "ul", "ol", "li", "dl", "dt", "dd",
  "blockquote", "pre", "code", "kbd", "samp", "var",
  "em", "strong", "b", "i", "u", "s", "small", "sub", "sup", "mark", "abbr", "cite", "q", "time",
  "a", "img", "figure", "figcaption",
  "table", "thead", "tbody", "tfoot", "tr", "th", "td", "caption",
  "span", "div", "details", "summary",
]);

// Tags dropped with everything inside them: what they hold is not prose.
const DROPPED = new Set([
  "script", "style", "noscript", "template", "svg", "math",
  "iframe", "frame", "frameset", "object", "embed", "applet",
  "canvas", "video", "audio",
  "form", "select", "option", "textarea", "button", "input", "label",
  "head", "title", "link", "meta", "base",
]);

const ATTRS = {
  a: ["href", "title"],
  img: ["src", "alt", "title"],
  td: ["colspan", "rowspan"],
  th: ["colspan", "rowspan"],
  abbr: ["title"],
  time: ["datetime"],
};

// An address the reader may follow: an anchor inside the article, or http(s) once a
// relative address has been resolved against the page the article came from.
function safeUrl(value, base) {
  const raw = String(value).trim();
  if (raw.startsWith("#")) return raw;
  try {
    // The parser has already turned character references into characters, and the url
    // parser drops a tab or a newline inside a scheme, so `jav&#x09;ascript:alert(1)` is
    // `javascript:alert(1)` by the time it gets here - and is refused like it.
    const url = new URL(raw, base || undefined);
    return url.protocol === "http:" || url.protocol === "https:" ? url.href : null;
  } catch (error) {
    return null;
  }
}

function rebuild(node, target, base) {
  for (const child of Array.from(node.childNodes)) {
    if (child.nodeType === 3) {
      target.append(document.createTextNode(child.nodeValue));
      continue;
    }
    if (child.nodeType !== 1) continue;
    const tag = child.tagName.toLowerCase();
    if (DROPPED.has(tag)) continue;
    if (!TAGS.has(tag)) {
      // A wrapper this list does not know: the tag goes, what a reader would want inside
      // it stays.
      rebuild(child, target, base);
      continue;
    }
    const copy = document.createElement(tag);
    for (const name of ATTRS[tag] || []) {
      const value = child.getAttribute(name);
      if (value === null) continue;
      if (name === "href" || name === "src") {
        const url = safeUrl(value, base);
        if (url !== null) copy.setAttribute(name, url);
      } else {
        copy.setAttribute(name, value);
      }
    }
    rebuild(child, copy, base);
    target.append(copy);
  }
}

// The article as a fragment of clean nodes, ready to be appended.
export function cleanArticle(html, base) {
  const parsed = new DOMParser().parseFromString(String(html), "text/html");
  const out = document.createDocumentFragment();
  rebuild(parsed.body, out, base);
  return out;
}

async function boot() {
  // The reader is a page of the interface too: its empty and error lines follow the same
  // language setting the other internal pages do.
  const settings = await invoke("settings_get").catch(() => null);
  setLanguage((settings && settings.language) || "en");

  try {
    const article = await invoke("article_get");
    if (!article || !article.html) {
      body.replaceChildren();
      const empty = document.createElement("p");
      empty.className = "empty";
      empty.textContent = t("No article could be found on that page.");
      body.append(empty);
      return;
    }
    title.textContent = article.title || "";
    byline.textContent = article.byline || "";
    // The extracted markup is the article, so it is laid out as markup rather than escaped
    // into its tags. It came from the page the reader asked, and it is rebuilt from the
    // lists above, so what lands here is the article and nothing else.
    body.replaceChildren(cleanArticle(article.html, article.source));
    src.textContent = article.source || "";
    if (article.title) document.title = article.title;
  } catch (error) {
    body.textContent = t("Could not read the article:") + " " + String(error);
  }
}

boot();
