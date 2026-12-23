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

async function boot() {
  // The reader is a page of the interface too: its empty and error lines follow the same
  // language setting the other internal pages do.
  const settings = await invoke("settings_get").catch(() => null);
  setLanguage((settings && settings.language) || "en");

  try {
    const article = await invoke("article_get");
    if (!article || !article.html) {
      body.innerHTML = "";
      const empty = document.createElement("p");
      empty.className = "empty";
      empty.textContent = t("No article could be found on that page.");
      body.append(empty);
      return;
    }
    title.textContent = article.title || "";
    byline.textContent = article.byline || "";
    // The extracted markup is the article, so it is inserted as markup: escaping it
    // would print the tags instead of the story. It came from the page over a command
    // only an app page may answer.
    body.innerHTML = article.html;
    src.textContent = article.source || "";
    if (article.title) document.title = article.title;
  } catch (error) {
    body.textContent = t("Could not read the article:") + " " + String(error);
  }
}

boot();
