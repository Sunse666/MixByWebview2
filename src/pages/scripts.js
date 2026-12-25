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
  extensions: "http://tauri.localhost/pages/extensions.html",
  downloads: "http://tauri.localhost/pages/downloads.html",
  settings: "http://tauri.localhost/pages/settings.html",
};

/**
 * The backend names a timing by the short word it stores ("start"/"end"/"idle"); the
 * dictionary is keyed by Chrome's names for the same timings.
 */
const RUN_AT_NAMES = {
  start: "document_start",
  end: "document_end",
  idle: "document_idle",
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
      invoke("tab_navigate", { url: page }).catch(() =>
        invoke("tab_new", { url: page }).catch((error) => {
          const detail = (error && (error.message || error.code)) || String(error);
          toast(String(detail), true);
        }),
      );
    });
  }
  nav.append(item);
}

async function boot() {
  const settings = await invoke("settings_get").catch(() => null);
  setLanguage((settings && settings.language) || "en");
  setFeedbackText(t("Saved"), t("Could not save:"));
  document.title = t("Userscripts");

  navItem("⟲", "History", false, PAGES.history);
  navItem("☆", "Bookmarks", false, PAGES.bookmarks);
  navItem("⧉", "Extensions", false, PAGES.extensions);
  navItem("⇩", "Downloads", false, PAGES.downloads);
  navItem("⚙", "Settings", false, PAGES.settings);

  const head = document.createElement("h2");
  head.textContent = t("Userscripts");
  main.append(head);

  const bar = document.createElement("div");
  bar.className = "toolbar";
  const folder = document.createElement("button");
  folder.className = "button";
  folder.textContent = t("Open scripts folder");
  folder.addEventListener("click", () => acts("open_dir", { which: "scripts" }));
  const fresh = document.createElement("button");
  fresh.className = "button";
  fresh.textContent = t("New script");
  fresh.addEventListener("click", () => openEditor(null));
  bar.append(folder, fresh);
  main.append(bar);

  const grid = document.createElement("div");
  grid.className = "grid";
  main.append(grid);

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
  main.insertBefore(restartBar, grid);

  /**
   * The list read from the backend at startup, then kept in step here.
   *
   * script_list answers with that startup snapshot, so reading it again after a rename or a
   * removal put the switch or the card straight back where it was.
   */
  let scripts = (await invoke("script_list").catch(() => [])) || [];

  // The editor works on the whole file, header included: the header is the part that
  // decides where and when a script runs, so splitting it into fields would hide half of
  // what a script is. A failed save keeps the draft on screen because the usual reason is
  // a header the scanner cannot parse, which is editable right there.
  const editor = document.createElement("div");
  editor.className = "card";
  editor.hidden = true;
  const editorTitle = document.createElement("div");
  editorTitle.className = "card-title";
  const editorSource = document.createElement("textarea");
  editorSource.className = "json-box";
  editorSource.rows = 16;
  editorSource.spellcheck = false;
  editorSource.wrap = "off";
  const editorNote = document.createElement("div");
  editorNote.className = "card-note";
  const editorActions = document.createElement("div");
  editorActions.className = "card-actions";
  const editorSave = document.createElement("button");
  editorSave.className = "button";
  editorSave.textContent = t("Save");
  const editorCancel = document.createElement("button");
  editorCancel.className = "button";
  editorCancel.textContent = t("Cancel");
  editorActions.append(editorSave, editorCancel);
  editor.append(editorTitle, editorSource, editorNote, editorActions);
  main.insertBefore(editor, grid);

  let editingPath = null;
  let editorSeq = 0;

  const template = () =>
    [
      "// ==UserScript==",
      "// @name " + t("New script"),
      "// @match https://example.com/*",
      "// @run-at document-end",
      "// ==/UserScript==",
      "",
      "(function () {",
      "  // " + t("Your code here"),
      "})();",
      "",
    ].join("\n");

  function openEditor(script) {
    const seq = ++editorSeq;
    editorNote.textContent = "";
    if (!script) {
      editingPath = null;
      editorTitle.textContent = t("New script");
      editorSource.value = template();
      editor.hidden = false;
      editorSource.focus();
      return;
    }
    invoke("script_read", { path: script.path }).then(
      (text) => {
        if (seq !== editorSeq) return;
        editingPath = script.path;
        editorTitle.textContent = t("Edit script");
        editorSource.value = String(text);
        editor.hidden = false;
        editorSource.focus();
      },
      (error) => {
        if (seq !== editorSeq) return;
        const detail = (error && (error.message || error.code)) || String(error);
        toast(String(detail), true);
      },
    );
  }

  editorCancel.addEventListener("click", () => {
    editorSeq += 1;
    editor.hidden = true;
    editingPath = null;
  });

  editorSave.addEventListener("click", async () => {
    editorSave.disabled = true;
    editorNote.textContent = "";
    const saved = await invoke("script_save", {
      path: editingPath,
      source: editorSource.value,
    }).then(
      (value) => value,
      (error) => {
        const detail = (error && (error.message || error.code)) || String(error);
        editorNote.textContent = t("Could not save:") + " " + String(detail);
        return null;
      },
    );
    editorSave.disabled = false;
    if (!saved) return;
    const index = scripts.findIndex((item) => item.path === editingPath);
    if (index >= 0) scripts[index] = saved;
    else scripts.push(saved);
    scripts.sort((a, b) => a.name.localeCompare(b.name));
    editingPath = null;
    editor.hidden = true;
    restartBar.hidden = false;
    paint();
  });

  const paint = () => {
    grid.replaceChildren();

    if (!scripts.length) {
      const empty = document.createElement("div");
      empty.className = "empty";
      empty.textContent = t("No userscripts.");
      // Into the grid, which paint() replaces: appending to main left the message there
      // after a later paint found scripts again.
      grid.append(empty);
      return;
    }

    for (const script of scripts) {
      const card = document.createElement("div");
      card.className = "card";

      const title = document.createElement("div");
      title.className = "card-title";
      title.textContent = script.name;

      const runAt = document.createElement("div");
      runAt.className = "card-note";
      // The backend names the timing by what the script asked for ("start"/"end"/"idle"),
      // while the dictionary is keyed by Chrome's names for the same timings.
      const runAtName = RUN_AT_NAMES[script.run_at] || "document_end";
      const version = script.version ? "v" + script.version + " · " : "";
      // A script may match through @include only; showing just @match left the line ending
      // in a bare separator.
      const patterns = (script.matches || []).concat(script.includes || []);
      runAt.textContent = version + t(runAtName) + " · " + patterns.slice(0, 3).join(", ");

      const actions = document.createElement("div");
      actions.className = "card-actions";

      const toggle = document.createElement("button");
      toggle.className = "switch";
      toggle.setAttribute("role", "switch");
      toggle.setAttribute("aria-checked", String(!script.disabled));
      toggle.title = script.disabled ? t("Disabled") : t("Enabled");
      toggle.addEventListener("click", async () => {
        const enable = toggle.getAttribute("aria-checked") !== "true";
        toggle.disabled = true;
        // withFeedback turns a failed save into a resolved undefined. On success the command
        // answers the renamed file's path, which the card keeps: the old path no longer
        // exists on disk, so the next click or a removal would be refused.
        const next = await invoke("script_set_enabled", {
          path: script.path,
          enabled: enable,
        }).catch(() => undefined);
        toggle.disabled = false;
        if (next === undefined) return;
        script.disabled = !enable;
        script.path = next || script.path;
        restartBar.hidden = false;
        paint();
      });

      const edit = document.createElement("button");
      edit.className = "button";
      edit.textContent = t("Edit");
      edit.addEventListener("click", () => openEditor(script));

      const remove = document.createElement("button");
      remove.className = "button";
      remove.textContent = t("Remove");
      remove.addEventListener("click", async () => {
        remove.disabled = true;
        // script_remove is not one of the writes withFeedback reports, so its failure has to
        // be said here; an empty catch used to leave the card on screen as if nothing happened.
        const removed = await invoke("script_remove", { path: script.path }).then(
          () => true,
          (error) => error,
        );
        remove.disabled = false;
        if (removed !== true) {
          const detail = (removed && (removed.message || removed.code)) || removed;
          toast(String(detail || t("Could not remove:")), true);
          return;
        }
        scripts = scripts.filter((item) => item !== script);
        // The loader is compiled at startup, so the script still runs in new tabs until the
        // browser is restarted.
        restartBar.hidden = false;
        paint();
      });

      const spacer = document.createElement("div");
      spacer.className = "spacer";

      actions.append(edit, remove, spacer, toggle);
      if (script.description) {
        const description = document.createElement("div");
        description.className = "card-note";
        description.textContent = script.description;
        card.append(title, description, runAt, actions);
      } else {
        card.append(title, runAt, actions);
      }
      grid.append(card);
    }
  };

  await paint();
}

boot();