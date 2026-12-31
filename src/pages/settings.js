// The settings page: builds each section and folds them into the sidebar order.
import { setLanguage, t } from "../i18n.js";
import { withFeedback, setFeedbackText } from "./feedback.js";
import { internalPage } from "../address.js";
import { addNavItem, groupSections } from "./settings/shell.js";
import { buildClearData } from "./settings/sections/clear-data.js";
import { buildStartup } from "./settings/sections/startup.js";
import { buildBookmarks } from "./settings/sections/bookmarks.js";
import { buildBrowsing } from "./settings/sections/browsing.js";
import { buildGecko } from "./settings/sections/gecko.js";
import { buildSearch } from "./settings/sections/search.js";
import { buildLanguage } from "./settings/sections/language.js";
import { buildAppearance } from "./settings/sections/appearance.js";
import { buildPerformance } from "./settings/sections/performance.js";
import { buildTabs } from "./settings/sections/tabs.js";
import { buildDrag } from "./settings/sections/drag.js";
import { buildGestures } from "./settings/sections/gestures.js";
import { buildNewtab } from "./settings/sections/newtab.js";
import { buildShortcuts } from "./settings/sections/shortcuts.js";
import { buildBackup } from "./settings/sections/backup.js";
import { buildBrowser } from "./settings/sections/browser.js";
import { buildPermissions } from "./settings/sections/permissions.js";

const invoke = withFeedback(window.__TAURI__.core.invoke);

const nav = document.getElementById("nav");
const main = document.getElementById("main");

const SECTIONS = [
  buildStartup,
  buildBookmarks,
  buildBrowsing,
  buildGecko,
  buildSearch,
  buildLanguage,
  buildAppearance,
  buildPerformance,
  buildTabs,
  buildDrag,
  buildGestures,
  buildNewtab,
  buildShortcuts,
  buildBackup,
  buildBrowser,
  buildPermissions,
  buildClearData,
];

async function boot() {
  const settings = (await invoke("settings_get").catch(() => null)) || {};
  setLanguage((settings && settings.language) || "en");
  setFeedbackText(t("Saved"), t("Could not save:"));
  document.title = t("Settings");

  const pages = {
    history: internalPage("history"),
    bookmarks: internalPage("bookmarks"),
    extensions: internalPage("extensions"),
    downloads: internalPage("downloads"),
  };
  addNavItem(nav, "⟲", "History", false, pages.history);
  addNavItem(nav, "☆", "Bookmarks", false, pages.bookmarks);
  addNavItem(nav, "⧉", "Extensions", false, pages.extensions);
  addNavItem(nav, "⇩", "Downloads", false, pages.downloads);
  addNavItem(nav, "⚙", "Settings", true, null);

  const ctx = { settings, invoke };
  const info = (await invoke("app_info").catch(() => null)) || {};
  for (const build of SECTIONS) {
    // The Gecko view embeds a Windows program; there is nothing to configure elsewhere.
    if (build === buildGecko && info.os !== "windows") continue;
    main.append(...build(ctx));
  }
}

boot().then(() => {
  groupSections(nav, main);
});
