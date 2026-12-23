import { setLanguage, t } from "../i18n.js";
import { toast, withFeedback, setFeedbackText } from "./feedback.js";

const invoke = withFeedback(window.__TAURI__.core.invoke);

/**
 * Runs a command that opens something outside the page, and says why when it cannot.
 *
 * These used to end in `.catch(() => {})`, so a refused folder or a restart that did not
 * happen looked like a button that does nothing.
 */
function acts(command, args) {
  invoke(command, args).catch((error) => {
    const detail = (error && (error.message || error.code)) || String(error);
    toast(String(detail), true);
  });
}

const nav = document.getElementById("nav");
const main = document.getElementById("main");

const PAGES = {
  history: "http://tauri.localhost/pages/history.html",
  bookmarks: "http://tauri.localhost/pages/bookmarks.html",
  settings: "http://tauri.localhost/pages/settings.html",
};

function navItem(glyph, label, active, page) {
  const item = document.createElement("div");
  item.className = "nav-item" + (active ? " active" : "");
  const icon = document.createElement("span");
  icon.textContent = glyph;
  const text = document.createElement("span");
  text.textContent = t(label);
  item.append(icon, text);
  if (page) {
    item.addEventListener("click", () => {
      invoke("tab_navigate", { url: page }).catch(() => invoke("tab_new", { url: page }).catch(() => {}));
    });
  }
  nav.append(item);
}

async function boot() {
  const settings = await invoke("settings_get").catch(() => null);
  setLanguage((settings && settings.language) || "en");
  setFeedbackText(t("Saved"), t("Could not save:"));
  document.title = t("Extensions");

  navItem("⟲", "History", false, PAGES.history);
  navItem("☆", "Bookmarks", false, PAGES.bookmarks);
  navItem("⧉", "Extensions", true, null);
  navItem("⚙", "Settings", false, PAGES.settings);

  const head = document.createElement("h2");
  head.textContent = t("Extensions");
  main.append(head);

  const restartBar = document.createElement("div");
  restartBar.className = "toolbar";
  restartBar.hidden = true;
  const restartHint = document.createElement("span");
  restartHint.className = "card-note";
  restartHint.textContent = t("Restart to apply");
  const restart = document.createElement("button");
  restart.className = "button";
  restart.textContent = t("Restart now");
  restart.addEventListener("click", () => acts("app_restart"));
  restartBar.append(restartHint, restart);
  main.append(restartBar);

  const live = (await invoke("extension_live_list").catch(() => [])) || [];
  if (live.length) {
    const head = document.createElement("h2");
    head.textContent = t("Loaded by the browser");
    head.style.margin = "0 0 10px";
    main.append(head);
    const liveNote = document.createElement("div");
    liveNote.className = "card-note";
    liveNote.style.margin = "0 0 8px";
    liveNote.textContent = t("What the browser actually loaded, built into it included; the switches are on the cards below");
    main.append(liveNote);

    const liveCard = document.createElement("div");
    liveCard.className = "card";
    liveCard.style.maxWidth = "720px";
    liveCard.style.marginBottom = "18px";

    for (const item of live) {
      const line = document.createElement("div");
      line.className = "entry";
      const name = document.createElement("span");
      name.className = "title";
      name.textContent = item.name || item.id;
      const id = document.createElement("span");
      id.className = "host";
      id.textContent = item.id;

      const state = document.createElement("span");
      state.className = "card-note";
      state.textContent = item.enabled ? t("Enabled") : t("Disabled");

      line.append(name, id, state);
      liveCard.append(line);
    }
    main.append(liveCard);
  }

  const grid = document.createElement("div");
  grid.className = "grid";
  main.append(grid);

  const list = (await invoke("ext_list").catch(() => [])) || [];
  const loaded = list.filter((ext) => ext.status === "loaded" || ext.status === "off");

  if (!loaded.length) {
    const empty = document.createElement("div");
    empty.className = "empty";
    empty.textContent = t("No extensions loaded.");
    main.append(empty);
    return;
  }

  let hidden = new Set(settings.hidden_extensions || []);
  const disabledList = settings.disabled_extensions || [];

  for (const ext of loaded) {
    const card = document.createElement("div");
    card.className = "card";
    const note2 = document.createElement("div");
    note2.className = "card-note";
    note2.textContent = "";

    const top = document.createElement("div");
    top.className = "card-head";
    if (ext.icon) {
      const img = document.createElement("img");
      img.src = ext.icon;
      img.alt = "";
      top.append(img);
    }
    const title = document.createElement("div");
    title.className = "card-title";
    title.textContent = ext.version ? ext.name + " " + ext.version : ext.name;
    top.append(title);
    card.append(top);

    const note = document.createElement("div");
    note.className = "card-note";
    note.textContent = ext.description || t("No description");
    card.append(note);

    const meta = document.createElement("div");
    meta.className = "card-note";
    meta.textContent = "MV" + ext.manifest_version + " · " + ext.dir;
    card.append(meta);

    if (ext.permissions && ext.permissions.length) {
      const perms = document.createElement("div");
      perms.className = "card-note";
      perms.textContent = t("Permissions") + ": " + ext.permissions.slice(0, 6).join(", ");
      card.append(perms);
    }

    const actions = document.createElement("div");
    actions.className = "card-actions";

    const folder = document.createElement("button");
    folder.className = "button";
    folder.textContent = t("Open folder");
    folder.addEventListener("click", () => acts("open_dir", { which: "extensions" }));
    actions.append(folder);

    const spacer = document.createElement("div");
    spacer.className = "spacer";
    actions.append(spacer);

    const bar = document.createElement("button");
    bar.className = "button";
    // Keyed on the copy name, with the display name still accepted for a list an older build
    // wrote: two extensions may share a display name, and storing that made hiding one hide
    // both - the same fault the disabled list had.
    const myKeys = [ext.key, ext.name].filter(Boolean);
    const isHidden = () => myKeys.some((one) => hidden.has(one));
    const syncBar = () => {
      bar.textContent = isHidden() ? t("Show in the toolbar") : t("Hide from the toolbar");
    };
    syncBar();
    bar.addEventListener("click", async () => {
      const next = new Set(hidden);
      if (isHidden()) for (const one of myKeys) next.delete(one);
      else next.add(ext.key || ext.name);
      const saved = await invoke("settings_set", { patch: { hidden_extensions: [...next] } });
      if (!saved) return;
      // `hidden` is what isHidden() reads; without storing the new set here the label
      // never flipped and a second click repeated the first one.
      hidden = next;
      syncBar();
    });
    actions.append(bar);

    const norm = (value) => String(value || "").toLowerCase().replace(/\s+/g, "");
    const liveEntry = live.find((item) => norm(item.name) === norm(ext.name))
      || live.find((item) => norm(item.name).includes(norm(ext.name)))
      || live.find((item) => norm(ext.name).includes(norm(item.name)) && norm(item.name).length > 3);
    // The list stores the copy key for entries this build wrote and the display name for
    // older ones; matching only the name showed a switched-off extension as enabled.
    const enabledNow = !(disabledList || []).some((entry) => myKeys.includes(entry));
    const toggle = document.createElement("button");
    toggle.className = "switch";
    toggle.setAttribute("role", "switch");
    toggle.setAttribute("aria-checked", String(enabledNow));
    toggle.title = t("Enabled");
    toggle.addEventListener("click", async () => {
      const on = toggle.getAttribute("aria-checked") === "true";
      toggle.disabled = true;
      // withFeedback turns a failed write into a resolved undefined, so a .catch here
      // never ran: the switch flipped and claimed success while the toast said it failed.
      // A successful extension_set answers null, which is not undefined.
      const result = await invoke("extension_set", {
        name: ext.name,
        enabled: !on,
        dir: ext.dir,
      });
      const done = result !== undefined;
      toggle.disabled = false;
      if (!done) {
        note2.textContent = t("Could not save:");
        return;
      }
      toggle.setAttribute("aria-checked", String(!on));
      note2.textContent = on ? t("Off after a restart") : t("On after a restart");
    });
    actions.append(toggle);

    card.append(note2, actions);
    grid.append(card);
  }
}

boot();