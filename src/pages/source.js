// The markup of the page this tab was opened from.
//
// It arrives through a command rather than in the url: a data url is refused by the
// webview, and a whole document does not fit in a hash.
import { setLanguage, t } from "../i18n.js";

const { invoke } = window.__TAURI__.core;

const out = document.getElementById("code");

async function boot() {
  // The source page is part of the interface too, so its error line follows the interface
  // language instead of always reading English.
  const settings = await invoke("settings_get").catch(() => null);
  setLanguage((settings && settings.language) || "en");

  try {
    out.textContent = (await invoke("source_get")) || "";
  } catch (error) {
    out.textContent = t("Could not read the source:") + " " + String(error);
  }
}

boot();
