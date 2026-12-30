import { setLanguage, t } from "../i18n.js";
import { toast, withFeedback, setFeedbackText } from "./feedback.js";
import { internalPage } from "../address.js";
import { reconcile, setText } from "../reconcile.js";

const invoke = withFeedback(window.__TAURI__.core.invoke);

/**
 * Runs a command that acts on a file, and says why when it cannot.
 *
 * These used to end in `.catch(() => {})`, so a file the reader had moved or deleted gave a
 * silent nothing on "Open" and looked like a dead button. The reason the backend returns is
 * the useful part.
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
  history: internalPage("history"),
  bookmarks: internalPage("bookmarks"),
  extensions: internalPage("extensions"),
  settings: internalPage("settings"),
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

function size(bytes) {
  if (bytes > 1024 * 1024) return (bytes / 1024 / 1024).toFixed(1) + " MB";
  if (bytes > 1024) return Math.round(bytes / 1024) + " KB";
  return bytes + " B";
}

async function boot() {
  const settings = await invoke("settings_get").catch(() => null);
  setLanguage((settings && settings.language) || "en");
  setFeedbackText(t("Saved"), t("Could not save:"));
  document.title = t("Downloads");

  navItem("⟲", "History", false, PAGES.history);
  navItem("☆", "Bookmarks", false, PAGES.bookmarks);
  navItem("⧉", "Extensions", false, PAGES.extensions);
  navItem("⇩", "Downloads", true, null);
  navItem("⚙", "Settings", false, PAGES.settings);

  const head = document.createElement("h2");
  head.textContent = t("Downloads");
  main.append(head);

  const bar = document.createElement("div");
  bar.className = "toolbar";
  const folder = document.createElement("button");
  folder.className = "button";
  folder.textContent = t("Open downloads folder");
  folder.addEventListener("click", () => acts("open_dir", { which: "downloads" }));
  const clear = document.createElement("button");
  clear.className = "button";
  clear.textContent = t("Clear list");
  clear.addEventListener("click", async () => {
    // download_clear is not one of the writes withFeedback reports, so a failed clear has to
    // be said here instead of looking like a list the backend chose not to empty.
    const cleared = await invoke("download_clear").then(
      () => true,
      (error) => error,
    );
    if (cleared !== true) {
      const detail = (cleared && (cleared.message || cleared.code)) || cleared;
      toast(String(detail || t("Could not clear:")), true);
      return;
    }
    // The backend keeps the rows that are still running; repaint from what it kept rather
    // than the list held here, which still has every finished row the clear just removed.
    tasks = (await invoke("download_list").catch(() => tasks.filter((task) => task.state === "started"))) || [];
    paint(tasks);
  });
  bar.append(folder, clear);
  main.append(bar);

  const list = document.createElement("div");
  main.append(list);

  let tasks = [];

  // One row per download, kept for as long as the download is in the list. The page polls
  // once a second and a running download changes every time, and a list rebuilt on each poll
  // threw away the button a click had started on - so the click never happened.
  const rows = new Map();
  const refused = (error) => toast(String((error && (error.message || error.code)) || error), true);
  const stopped = (task) => task.paused || task.state === "interrupted" || task.state === "paused";
  const kindOf = (task) =>
    task.state === "started" || task.state === "interrupted" || task.state === "paused"
      ? "running"
      : task.state === "failed"
        ? "failed"
        : "done";
  const button = (label, run) => {
    const el = document.createElement("button");
    el.className = "button";
    el.textContent = label;
    el.addEventListener("click", run);
    return el;
  };

  // The buttons read the task as it is when they are pressed, not as it was when the row
  // first appeared: a row outlives many answers about the same download.
  const makeRow = () => {
    const row = document.createElement("div");
    row.className = "entry";
    const name = document.createElement("span");
    name.className = "title";
    const state = document.createElement("span");
    state.className = "host";
    row.append(name, state);
    const record = { el: row, name, state, task: null, kind: "", pause: null };
    record.pause = button("", async () => {
      const task = record.task;
      await invoke("download_pause", { id: task.id, paused: !stopped(task) }).catch(refused);
    });
    const reveal = button(t("Show in folder"), () => acts("download_reveal", { id: record.task.id }));
    record.buttons = {
      // Both stopped states keep their bytes, so both offer the same button - but only
      // one of them was asked for, and the row should say which.
      running: [
        record.pause,
        button(t("Cancel"), async () => {
          await invoke("download_cancel", { id: record.task.id }).catch(refused);
        }),
      ],
      // Nothing to open: the file is partial at best. Offer the download again instead.
      //
      // Through `download_retry`, which continues the row that is already there. This used
      // to call `download_url`, and that made a second row for the same file, lost the
      // bytes the first attempt had written, and left the failed row beside its replacement.
      failed: [
        button(t("Try again"), async () => {
          await invoke("download_retry", { id: record.task.id }).catch(refused);
        }),
        reveal,
      ],
      done: [button(t("Open"), () => acts("download_open", { id: record.task.id })), reveal],
    };
    return record;
  };

  const updateRow = (record, task) => {
    record.task = task;
    setText(record.name, task.file_name || task.url);
    // A queued download has moved no bytes, which from here looks exactly like one that is
    // running slowly. Saying which it is turns "is it broken?" into "wait".
    const parts = [t(task.queued ? "Waiting for a slot" : task.state) || task.state];
    if (task.bytes) parts.push(size(task.bytes));
    if (task.state === "started" && task.speed) parts.push(size(task.speed) + "/s");
    if (task.total && task.state !== "finished") {
      parts.push(Math.min(100, Math.round((task.bytes / task.total) * 100)) + "%");
    }
    // Why it failed, in the words the backend chose: "this server needs you to sign in
    // first" is the difference between a retry worth making and one that is not.
    if (task.state === "failed" && task.error) parts.push(t(task.error) || task.error);
    setText(record.state, parts.join(" · "));
    const kind = kindOf(task);
    if (kind === "running") setText(record.pause, stopped(task) ? t("Resume") : t("Pause"));
    if (record.kind !== kind) {
      // Only the buttons are replaced, and only when what a row offers has changed.
      record.kind = kind;
      record.el.replaceChildren(record.name, record.state, ...record.buttons[kind]);
    }
  };

  const emptyNote = document.createElement("div");
  emptyNote.className = "empty";
  emptyNote.textContent = t("No downloads.");
  const NOTHING = "nothing";

  const paint = (items) => {
    if (!items.length) {
      reconcile(list, rows, [NOTHING], (item) => item, () => ({ el: emptyNote }), () => {});
      return;
    }
    // Newest first: the list on disk is in the order the files were started, and the one
    // just fetched is the one worth seeing.
    reconcile(list, rows, items.slice().reverse(), (task) => task.id, makeRow, updateRow);
  };

  tasks = (await invoke("download_list").catch(() => [])) || [];
  paint(tasks);

  setInterval(async () => {
    // A poll that could not read the file leaves the rows on screen alone instead of
    // flashing "No downloads" until the next one.
    const fresh = await invoke("download_list").catch(() => null);
    if (!fresh) return;
    if (JSON.stringify(fresh) !== JSON.stringify(tasks)) {
      tasks = fresh;
      paint(tasks);
    }
  }, 1000);
}

boot();
