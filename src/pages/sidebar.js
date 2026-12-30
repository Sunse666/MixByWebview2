// The sidebar: bookmarks, downloads and history in one column.
import { setLanguage, t } from "../i18n.js";
import { toast, withFeedback, setFeedbackText } from "./feedback.js";
import { reconcile, setText } from "../reconcile.js";

const { listen } = window.__TAURI__.event;

const invoke = withFeedback(window.__TAURI__.core.invoke);

const tabs = document.getElementById("tabs");
const body = document.getElementById("body");

const ALL_VIEWS = ["bookmarks", "downloads", "history", "tabs"];
const LABELS = { bookmarks: "Bookmarks", downloads: "Downloads", history: "History", tabs: "Tabs" };
let views = ALL_VIEWS.slice();
let current = "bookmarks";
let tabSnapshot = null;

/// Only a real image source is worth an img tag: a site without an icon reports an
/// empty data url, which would paint the browser's broken-image glyph instead.
function realIcon(value) {
  const text = String(value || "").trim();
  return (
    (text.startsWith("data:image/") && text.length > 64) ||
    text.startsWith("http://") ||
    text.startsWith("https://")
  );
}

/// Runs a click's action and says why when it cannot: opening a download whose file was
/// moved and a tab that refused to open are both worth a reason rather than nothing.
function act(run) {
  Promise.resolve()
    .then(run)
    .catch((error) => {
      const detail = (error && (error.message || error.code)) || String(error);
      toast(String(detail), true);
    });
}

function row(label, host, icon, run) {
  const line = document.createElement("div");
  line.className = "row";
  if (realIcon(icon)) {
    const image = document.createElement("img");
    image.src = icon;
    image.alt = "";
    image.addEventListener("error", () => image.remove());
    line.append(image);
  }
  const text = document.createElement("span");
  text.className = "label";
  text.textContent = label;
  line.append(text);
  let where = null;
  if (host) {
    where = document.createElement("span");
    where.className = "host";
    where.textContent = host;
    line.append(where);
  }
  line.addEventListener("click", () => act(run));
  // The two text parts, kept on the element so a caller can update a row in place.
  line.label = text;
  line.host = where;
  return line;
}

function empty(message) {
  const note = document.createElement("div");
  note.className = "empty";
  note.textContent = message;
  return note;
}

// The download rows, by id. A download reports progress several times a second, and the
// panel was rebuilt on every report: the row a click had started on was gone before the
// press ended, so clicking a download while one was running did nothing. The rows are made
// once and updated in place.
const downloadRows = new Map();
const NOTHING = "nothing";

function downloadRow(item) {
  const record = { el: null, item, line: null };
  // A space for the status, so the row has the second text part from the start.
  record.line = record.el = row("", " ", null, () => invoke("download_open", { id: record.item.id }));
  return record;
}

function updateDownloadRow(record, item) {
  record.item = item;
  const status = item.queued ? "Waiting for a slot" : item.state || "";
  setText(record.line.label, item.file_name || item.url || "");
  setText(record.line.host, t(status) || status);
}

/// Set before the first await so an older paint that resolves after a newer one is dropped
/// instead of appending its rows to the panel the newer one drew.
let paintSeq = 0;

async function paint() {
  const seq = ++paintSeq;
  const stale = () => seq !== paintSeq;
  for (const button of tabs.children) {
    button.classList.toggle("on", button.dataset.view === current);
  }
  // The download rows are reconciled in place, so nothing is cleared under them: a rebuild
  // between the two halves of a click is what made a row impossible to press.
  if (current !== "downloads") body.replaceChildren();

  if (current === "bookmarks") {
    const [items, icons] = await Promise.all([
      invoke("bookmark_list").catch(() => []),
      invoke("favicon_map").catch(() => ({})),
    ]);
    if (stale()) return;
    const list = items || [];
    const map = icons || {};
    if (!list.length) return body.append(empty(t("No bookmarks yet")));
    for (const item of list) {
      const host = hostOf(item.url);
      body.append(
        row(item.title || item.url, host, map[host.toLowerCase()], () =>
          invoke("tab_navigate", { url: item.url }),
        ),
      );
    }
    return;
  }

  if (current === "downloads") {
    const items = (await invoke("download_list").catch(() => [])) || [];
    if (stale()) return;
    if (!items.length) {
      reconcile(body, downloadRows, [NOTHING], (item) => item, () => ({ el: empty(t("No downloads")) }), () => {});
      return;
    }
    reconcile(body, downloadRows, items, (item) => item.id, downloadRow, updateDownloadRow);
    return;
  }

  if (current === "tabs") {
    const list = tabSnapshot || (await invoke("tab_list").catch(() => null));
    if (stale()) return;
    return renderTabs(list);
  }

  const visits = (await invoke("history_list", { limit: 50 }).catch(() => [])) || [];
  if (stale()) return;
  if (!visits.length) return body.append(empty(t("No history yet")));
  const seen = new Set();
  for (const visit of visits) {
    if (seen.has(visit.url)) continue;
    seen.add(visit.url);
    body.append(
      row(visit.title || visit.url, hostOf(visit.url), visit.icon, () =>
        invoke("tab_navigate", { url: visit.url }),
      ),
    );
  }
}

function renderTabs(list) {
  body.replaceChildren();
  const items = (list && list.tabs) || [];
  if (!items.length) return body.append(empty(t("No tabs")));
  for (const item of items) {
    const label = item.title || t(item.incognito ? "Incognito" : "New tab");
    const line = row(label, hostOf(item.url), item.icon, () => invoke("tab_select", { id: item.id }));
    line.addEventListener("auxclick", (event) => {
      if (event.button !== 1) return;
      event.preventDefault();
      act(() => invoke("tab_close", { id: item.id }));
    });
    if (list.selected === item.id) line.classList.add("on");
    body.append(line);
  }
}

window.__mixSidebarSide = (value) => {
  side = value === "right" ? "right" : "left";
  placeGrip();
};

window.__mixSidebarTabs = (list) => {
  tabSnapshot = list;
  if (current === "tabs") {
    // A paint for this view may still be waiting on `tab_list`; this newer snapshot wins,
    // so the older request's answer has to be treated as stale instead of redrawn over it.
    paintSeq += 1;
    renderTabs(list);
  }
};

function hostOf(url) {
  try {
    return new URL(url).hostname.replace(/^www\./, "");
  } catch {
    return "";
  }
}

const grip = document.getElementById("grip");
const MIN_WIDTH = 180;
const MAX_WIDTH = 640;
let side = "left";
let drag = null;
let frame = 0;
let pending = 0;

function placeGrip() {
  grip.classList.toggle("right", side !== "right");
  grip.classList.toggle("left", side === "right");
}

function widthAt(state, event) {
  const raw = state.width + (event.screenX - state.x) * state.dir;
  return Math.min(MAX_WIDTH, Math.max(MIN_WIDTH, Math.round(raw)));
}

function schedule(width) {
  pending = width;
  if (frame) return;
  frame = requestAnimationFrame(() => {
    frame = 0;
    invoke("sidebar_resize", { width: pending, persist: false }).catch(() => {});
  });
}

grip.addEventListener("pointerdown", (event) => {
  if (event.button !== 0) return;
  event.preventDefault();
  grip.setPointerCapture(event.pointerId);
  document.body.classList.add("resizing");
  drag = { x: event.screenX, width: 0, dir: 1, from: 0, moves: 0, ready: false };
  const current = drag;
  act(async () => {
    const settings = await invoke("settings_get");
    if (!settings || drag !== current) return;
    side = settings.sidebar === "right" ? "right" : "left";
    placeGrip();
    current.width = settings.sidebar_width || 260;
    current.from = current.width;
    current.dir = side === "right" ? -1 : 1;
    current.ready = true;
  });
});

grip.addEventListener("pointermove", (event) => {
  if (!drag || !drag.ready) return;
  drag.moves += 1;
  schedule(widthAt(drag, event));
});

function endDrag(event) {
  if (!drag) return;
  const state = drag;
  drag = null;
  // A frame queued by the last move would otherwise run after the save and put the
  // slightly earlier width back on screen, unsaved.
  if (frame) cancelAnimationFrame(frame);
  frame = 0;
  document.body.classList.remove("resizing");
  if (!state.ready) {
    invoke("ui_log", { message: "sidebar resize: the grip let go before the settings arrived" }).catch(() => {});
    return;
  }
  // The live resize frames stay silent, but the width that is written down is worth an
  // error: a refused save used to leave the sidebar at a size it would not keep.
  invoke("sidebar_resize", { width: widthAt(state, event), persist: true }).catch((error) => {
    const detail = (error && (error.message || error.code)) || String(error);
    toast(String(detail), true);
  });
}

grip.addEventListener("pointerup", endDrag);
grip.addEventListener("pointercancel", endDrag);
grip.addEventListener("lostpointercapture", () => {
  if (!drag) return;
  invoke("ui_log", { message: "sidebar resize: the pointer was taken away (" + side + ")" }).catch(() => {});
  drag = null;
  if (frame) cancelAnimationFrame(frame);
  frame = 0;
  document.body.classList.remove("resizing");
});

/// Keeps the panels this build has, in the order the user arranged them.
///
/// This used to filter `ALL_VIEWS`, which threw the stored order away: a saved arrangement
/// was put back into the standard one every time the sidebar drew itself.
function knownViews(list) {
  const wanted = Array.isArray(list) ? list : [];
  const kept = [];
  for (const id of wanted) {
    if (ALL_VIEWS.includes(id) && !kept.includes(id)) kept.push(id);
  }
  return kept.length ? kept : ALL_VIEWS.slice();
}

/// Saves the arrangement; the settings round trip calls back into this page and re-renders.
let savedViews = views.slice();
function persistViews() {
  const previous = savedViews;
  renderButtons();
  paint();
  invoke("settings_set", { patch: { sidebar_views: views.slice() } })
    .catch(() => undefined)
    .then((stored) => {
      // withFeedback resolves undefined after its toast when the write failed; put the
      // last saved order back rather than showing an arrangement that was not stored.
      if (stored === undefined) {
        views = previous.slice();
        renderButtons();
        paint();
      } else {
        savedViews = views.slice();
      }
    });
}

function renderButtons() {
  if (!views.includes(current)) current = views[0];
  // One panel needs no row of buttons: the strip would only repeat its name.
  tabs.hidden = views.length <= 1;
  tabs.replaceChildren();
  if (tabs.hidden) return;
  let dragged = null;
  const clearMarks = () => {
    for (const other of tabs.querySelectorAll(".side-tab")) {
      other.classList.remove("is-dragging", "is-drop");
    }
  };
  for (const view of views) {
    const button = document.createElement("button");
    button.className = "side-tab";
    button.dataset.view = view;
    button.textContent = t(LABELS[view]);
    button.draggable = true;
    button.addEventListener("click", () => {
      current = view;
      paint();
    });
    // These buttons are the panel order, so dragging them is the shortest way to change it.
    button.addEventListener("dragstart", (event) => {
      dragged = view;
      button.classList.add("is-dragging");
      if (event.dataTransfer) {
        event.dataTransfer.effectAllowed = "move";
        // A drag does not start without data in some engines; the value is not read back.
        event.dataTransfer.setData("text/plain", view);
      }
    });
    button.addEventListener("dragend", () => {
      dragged = null;
      clearMarks();
    });
    button.addEventListener("dragover", (event) => {
      if (!dragged || dragged === view) return;
      event.preventDefault();
      button.classList.add("is-drop");
    });
    button.addEventListener("dragleave", () => button.classList.remove("is-drop"));
    button.addEventListener("drop", (event) => {
      event.preventDefault();
      if (!dragged || dragged === view) return;
      const from = views.indexOf(dragged);
      const to = views.indexOf(view);
      if (from < 0 || to < 0) return;
      views.splice(from, 1);
      views.splice(to, 0, dragged);
      dragged = null;
      clearMarks();
      persistViews();
    });
    tabs.append(button);
  }
}

document.addEventListener(
  "pointerdown",
  () => {
    if (!window.__mixOverlay) return;
    window.__mixOverlay = false;
    invoke("overlay_close").catch(() => {});
  },
  true,
);

window.__mixSidebarViews = (list) => {
  views = knownViews(list);
  savedViews = views.slice();
  renderButtons();
  paint();
};

async function boot() {
  const settings = await invoke("settings_get").catch(() => null);
  side = settings && settings.sidebar === "right" ? "right" : "left";
  placeGrip();
  setLanguage((settings && settings.language) || "en");
  setFeedbackText(t("Saved"), t("Could not save:"));

  views = knownViews(settings && settings.sidebar_views);
  savedViews = views.slice();
  renderButtons();
  await listen("bookmarks:changed", () => paint()).catch(() => {});
  // Only while the downloads are showing. A download reports progress several times a
  // second, and every report used to rebuild whichever panel was open - bookmarks, history
  // or tabs included - under a pointer that might be in the middle of a click.
  await listen("download:changed", () => {
    if (current === "downloads") paint();
  }).catch(() => {});
  // The list this panel shows is a snapshot, so a deletion made in the history page has
  // to reach it: without this, it kept showing rows that no longer existed.
  await listen("history:changed", () => paint()).catch(() => {});
  await paint();
}

boot();
