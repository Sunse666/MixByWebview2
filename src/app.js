// The chrome strip: tabs, address bar, toolbar, bookmarks and the key bridge the page forwards.
const { invoke } = window.__TAURI__.core;
const PAGE = Math.random().toString(36).slice(2, 6);
import { applyStatic, setLanguage, t } from "./i18n.js";
// What the address bar does with what was typed into it lives in `address.js`: the new tab
// page asks the same question, and answering it differently is what made a search typed
// there replace the tab with the "not a web address" page.
import { APP_ORIGIN, commitPlan, isAppUrl, isOpenableUrl } from "./address.js";
// What a key combination means is the backend's answer, from the settings: the strip only
// has to know which keys are bound at all, and spell them the way the table does.
import { boundCombos, comboOf } from "./shortcuts.js";
const { listen } = window.__TAURI__.event;

const root = document.documentElement;
const urlInput = document.getElementById("url");
const tabStrip = document.getElementById("tabs");

function reportError(what, error) {
  invoke("ui_log", {
    message: "ui error " + what + ": " + (error && error.message ? error.message : error),
  }).catch(() => {});
}
window.addEventListener("error", (event) =>
  reportError("uncaught", event.message + " @ " + (event.lineno || 0)),
);
window.addEventListener("unhandledrejection", (event) =>
  reportError("rejected", String(event.reason)),
);

let tabs = [];
let groups = [];
let dragging = null;
let settings = { bookmark_bar_mode: "never" };
let draggingBookmark = null;
let selected = null;
let hidePill = null;
let hoverThumb = null;
let thumbOpen = false;
let hoverSeq = 0;
/// Whether the address bar has the keyboard: the one thing "show the bar in use" tests.
let urlEditActive = false;
/// The last bookmark list handed to the renderer, so the bar can be redrawn when its
/// visibility changes without asking the backend for the list again.
let lastBookmarks = [];
const downloadPill = document.getElementById("download");
let announcedDownload = 0;

/// The tab that shows the Gecko view: what it holds is a runtime's window, not a webview.
const isGecko = (id) => /-tab-gecko(?:-\d+)?$/.test(String(id || ""));

/// The site a url belongs to, for the fallback letter an icon-less bookmark shows.
///
/// Deliberately forgiving: a bookmark can hold anything, and a malformed one should draw
/// with a "?" rather than take the whole bar down.
function hostOf(url) {
  try {
    return new URL(url).host || url;
  } catch (error) {
    return String(url || "").replace(/^[a-z]+:\/\//i, "").split("/")[0];
  }
}

// `announce` is false for the list read at boot. That list is history from disk, and
// announcing its last entry is why the same "OK <file>" came back on every start, long
// after that download had been closed: the pill announces what happens while the browser
// runs, it is not a status board. Anything unfinished is still in the downloads list.
function renderDownloads(tasks, announce = true) {
  const latest = tasks && tasks.length ? tasks[tasks.length - 1] : null;
  if (!announce || !latest) {
    downloadPill.hidden = true;
    return;
  }
  downloadPill.hidden = false;
  downloadPill.dataset.id = String(latest.id);
  if (latest.state === "started" && latest.id !== announcedDownload) {
    announcedDownload = latest.id;
    const box = downloadPill.getBoundingClientRect();
    invoke("overlay_open_at", {
      kind: "downloads",
      x: Math.round(Math.min(box.left, window.innerWidth - 370)),
      y: Math.round(box.bottom + 4),
    }).catch(() => {});
  }
  downloadPill.title = latest.path || latest.url;
  if (latest.state === "started") {
    const mb = (latest.bytes || 0) / (1024 * 1024);
    const rate = latest.speed
      ? " " + (latest.speed / (1024 * 1024)).toFixed(1) + " MB/s"
      : "";
    downloadPill.textContent = mb > 0.05
      ? `\u2193 ${mb.toFixed(1)} MB${rate} ${latest.file_name}`
      : "\u2193 " + latest.file_name;
  } else if (latest.state === "finished") {
    downloadPill.textContent = "OK " + latest.file_name;
  } else {
    downloadPill.textContent = "X " + latest.file_name;
  }
  if (hidePill) clearTimeout(hidePill);
  if (latest.state !== "started") {
    hidePill = setTimeout(() => {
      downloadPill.hidden = true;
    }, 8000);
  }
}

const LIGHT_THEME = {
  bg: "#f4f5f7",
  panel: "#ffffff",
  border: "#d8dbe0",
  text: "#1b1d21",
  muted: "#5f6672",
  accent: "#2f6fed",
  tab: "#e7eaef",
  tabText: "#1b1d21",
  url: "#eef1f5",
};

let activeTheme = null;
/// The mode the strip is drawn in: "dark", "light" or "system".
///
/// Kept beside the theme because `theme_apply` broadcasts a palette directly to the strip
/// and a preview must not paint over the light palette while that mode is selected.
let themeMode = "dark";

function prefersLight() {
  return window.matchMedia && window.matchMedia("(prefers-color-scheme: light)").matches;
}

function inLightMode() {
  return themeMode === "light" || (themeMode === "system" && prefersLight());
}

function applyThemeMode(mode) {
  const root = document.documentElement;
  themeMode = mode === "light" || mode === "system" ? mode : "dark";
  const light = inLightMode();
  if (!light) {
    root.style.colorScheme = "dark";
    if (activeTheme) applyTheme(activeTheme);
    return;
  }
  root.style.colorScheme = "light";
  const map = {
    "--bg": LIGHT_THEME.bg,
    "--panel": LIGHT_THEME.panel,
    "--border": LIGHT_THEME.border,
    "--text": LIGHT_THEME.text,
    "--muted": LIGHT_THEME.muted,
    "--accent": LIGHT_THEME.accent,
    "--tab": LIGHT_THEME.tab,
    "--tab-text": LIGHT_THEME.text,
    "--hover": "#e4e8ee",
    "--url-bg": LIGHT_THEME.url,
  };
  for (const [key, value] of Object.entries(map)) root.style.setProperty(key, value);
}

function applyTheme(theme) {
  // An unreadable theme leaves the stylesheet's defaults in place instead of throwing the
  // boot away before the address bar and the keyboard bridge are wired.
  if (!theme || !theme.colors) return;
  activeTheme = theme;
  // The light mode is a fixed palette, so a theme saved or previewed while it is on stays
  // remembered for the next switch back to dark instead of repainting the strip.
  if (inLightMode()) return;
  const s = root.style;
  s.setProperty("--bg", theme.colors.bg);
  s.setProperty("--panel", theme.colors.chrome);
  s.setProperty("--accent", theme.colors.accent);
  s.setProperty("--text", theme.colors.text);
  s.setProperty("--border", theme.colors.border);
  s.setProperty("--radius", `${theme.radius}px`);
  s.setProperty("--font-size", `${theme.font_size}px`);
  s.setProperty("--tab", theme.colors.tab);
  s.setProperty("--tab-text", theme.colors.tab_text);
  s.setProperty("--url-bg", theme.colors.url_bg);
  s.setProperty("--hover", theme.colors.hover);
  s.setProperty("--font-family", theme.font_family);
  s.setProperty("--tab-radius", `${theme.tab_radius}px`);
}

window.__mixApplyTheme = applyTheme;

/** The one group a tab belongs to, if any. */
function groupOf(id) {
  return (groups || []).find((group) => group.members.includes(id));
}

const stripLeft = document.createElement("button");
const stripRight = document.createElement("button");
for (const [button, glyph, dir] of [
  [stripLeft, "\u2039", -1],
  [stripRight, "\u203a", 1],
]) {
  button.className = "tab-scroll";
  button.textContent = glyph;
  button.hidden = true;
  button.addEventListener("click", () => {
    tabStrip.scrollBy({ left: dir * Math.max(160, tabStrip.clientWidth * 0.6), behavior: "smooth" });
  });
}
tabStrip.parentElement.insertBefore(stripLeft, tabStrip);
tabStrip.after(stripRight);

function syncStripScroll() {
  const more = tabStrip.scrollWidth - tabStrip.clientWidth;
  const left = tabStrip.scrollLeft;
  // The arrows are drawn only when the strip overflows AND the setting keeps them: a strip
  // that fits needs neither, and a reader who turned them off never wants either.
  const allowed = settings.tab_scroll_buttons !== false;
  stripLeft.hidden = !allowed || more <= 1 || left <= 1;
  stripRight.hidden = !allowed || more <= 1 || left >= more - 1;
}

/// The two tab settings that live in the stylesheet rather than in the layout code.
///
/// Both are read by `.tab`, which is built once per tab and never rebuilt, so they arrive as
/// a custom property and a class on the body rather than as something the renderer applies
/// to each element. Run at boot and again whenever the settings change.
function applyTabShape() {
  root.style.setProperty(
    "--tab-min",
    `${Math.round(Number(settings.tab_min_width) || 84)}px`,
  );
  document.body.classList.toggle("tabs-square", settings.tab_shape === "square");
  // The list button is drawn or not, but the element stays: hiding it keeps the strip's
  // layout from changing shape when the setting is toggled.
  const listButton = document.getElementById("tab-list");
  if (listButton) listButton.hidden = settings.tab_list_button === false;
  syncStripScroll();
}

tabStrip.addEventListener("scroll", syncStripScroll, { passive: true });
tabStrip.addEventListener(
  "wheel",
  (event) => {
    if (Math.abs(event.deltaY) <= Math.abs(event.deltaX)) return;
    event.preventDefault();
    // Two answers to the same gesture, and the setting decides which: walk the tabs, or
    // scroll the strip. Scrolling is the default because the strip can be wider than the
    // window and reaching a tab that is out of sight has to be possible somehow.
    if (settings.tab_wheel_switch) {
      const step = (event.deltaY > 0 ? 1 : -1) * Math.max(1, Number(settings.tab_scroll_speed) || 1);
      const index = tabs.findIndex((tab) => tab.id === selected);
      if (index >= 0 && tabs.length) {
        const next = (index + step + tabs.length * 8) % tabs.length;
        act("tab_select", { id: tabs[next].id });
      }
      return;
    }
    if (tabStrip.scrollWidth <= tabStrip.clientWidth) return;
    tabStrip.scrollLeft += event.deltaY;
    syncStripScroll();
  },
  { passive: false },
);
window.addEventListener("resize", syncStripScroll);

// Bound once, on the strip: see `watchHoverActivate` for why it is not per tab.
watchHoverActivate();
watchHoverPreview();

// The all-tabs button: the same panel Ctrl+Shift+A opens, because a list of tabs is a list
// of tabs whether it was asked for by a key or by a button.
document.getElementById("tab-list")?.addEventListener("click", () => openSearchPanel("tab_search"));

/// Whether the bookmarks bar is out because the pointer reached the left edge.
///
/// A second way for the bar to be shown, on top of `bookmark_bar_mode`: that setting says
/// whether the bar is part of the strip, this says it may also slide out on demand. The two
/// are independent - a reader who hides the bar and reveals it at the edge is the reader
/// this is for.
let barRevealed = false;
let barHideTimer = null;

/// Called from the page, through `bar_reveal`, when the pointer crosses into or out of the
/// left edge.
function onBarReveal(inside, delay) {
  if (!(Number(settings.bookmark_reveal_edge) > 0)) return;
  clearTimeout(barHideTimer);
  if (inside) {
    if (barRevealed) return;
    // The walk to the edge is a movement, not a rest: the wait is what keeps brushing past
    // the edge from pulling the strip open.
    barHideTimer = setTimeout(() => {
      barHideTimer = null;
      barRevealed = true;
      renderBookmarks(lastBookmarks);
    }, Math.max(0, Number(delay) || 0));
    return;
  }
  if (!barRevealed) return;
  barHideTimer = setTimeout(() => {
    barHideTimer = null;
    barRevealed = false;
    renderBookmarks(lastBookmarks);
  }, Math.max(0, Number(settings.bookmark_hide_delay) || 0));
}

// Holding the pointer over the strip keeps a revealed bar out. Without this the row would
// slide away again while the reader is reaching for it: the page stops reporting the edge
// the moment they leave it, and the strip they are aiming at is above the page.
for (const id of ["titlebar", "addressbar", "bookmarks"]) {
  const el = document.getElementById(id);
  if (!el) continue;
  el.addEventListener("pointerenter", () => clearTimeout(barHideTimer));
  el.addEventListener("pointerleave", () => {
    if (!barRevealed) return;
    clearTimeout(barHideTimer);
    barHideTimer = setTimeout(() => {
      barHideTimer = null;
      barRevealed = false;
      renderBookmarks(lastBookmarks);
    }, Math.max(0, Number(settings.bookmark_hide_delay) || 0));
  });
}


/// Closes every tab but the selected one, asking first when the settings say to.
///
/// The question is asked here rather than in the command: a command cannot show a dialog,
/// and the count that makes the question worth asking is already known on this side.
function closeOtherTabs() {
  const others = tabs.filter((tab) => tab.id !== selected).length;
  if (others < 2) {
    act("shortcut", { action: "close_other_tabs" });
    return;
  }
  if (settings.tab_close_warn) {
    const asked = window.confirm(
      t("Close {n} tabs?").replace("{n}", String(others)),
    );
    if (!asked) return;
  }
  act("shortcut", { action: "close_other_tabs" });
}


// A middle click on the empty part of the strip. Listened for on the strip and filtered to
// the empty part, so a click on a tab keeps its own handler.
tabStrip.addEventListener("auxclick", (event) => {
  if (event.button !== 1) return;
  if (event.target.closest && event.target.closest(".tab")) return;
  event.preventDefault();
  switch (settings.tab_middle_strip || "new_tab") {
    case "close_others":
      closeOtherTabs();
      break;
    case "nothing":
      break;
    default:
      act("tab_new", { url: null });
  }
});

const tabNodes = new Map();

/// Puts `el` at position `index` of the strip, moving it only when it is somewhere else.
///
/// `append` and `insertBefore` both count as a move even when the element ends up where it
/// already was, and a move between the two presses of a double click loses the event. The
/// order is compared first so the common case - a tab that did not change position - touches
/// nothing at all.
function placeInStrip(el, index) {
  const at = tabStrip.children[index];
  if (at === el) return;
  if (at) tabStrip.insertBefore(el, at);
  else tabStrip.append(el);
}


/// Opens a url the way one of the settings says that kind of link should open.
///
/// The four rows - bookmarks, the home button, search results, a typed address - share one
/// question: foreground tab, background tab, or this tab. `tab_new` already takes a
/// `background` flag, so the answer is turned into that plus the one case it cannot express:
/// "the current tab" is a navigation rather than a new tab.
///
/// `kind` is the settings key, so a caller says where the link came from and nothing else.
function openBy(kind, url, fallback = "foreground") {
  const where = settings[kind] || fallback;
  if (!url) return;
  if (where === "current") {
    act("tab_navigate", { url });
    return;
  }
  act("tab_new", { url, background: where === "background" });
}

/// The tab as it is now: handlers outlive several updates.
function tabById(id) {
  return tabs.find((item) => item.id === id) || { id, title: "", url: "", alive: false };
}

function groupById(id) {
  return (groups || []).find((group) => group.id === id);
}

let groupMenuOpen = false;
let groupMenuUntil = 0;

/** Where a group chip is, in window coordinates for the overlay. */
function openGroupMenu(group, x, y) {
  groupMenuOpen = true;
  groupMenuUntil = Date.now() + 8000;
  closeThumb();
  act("overlay_open_at", {
    kind: "group_menu&id=" + group.id,
    x: Math.round(x - 12),
    y: Math.round(y),
  });
}
/** A closed group takes one slot in the strip, the way Edge shows them. */
function groupChip(group) {
  const el = document.createElement("div");
  el.dataset.group = group.id;
  el.className = "tab group-chip" + (group.collapsed ? " closed" : "");
  el.style.setProperty("--group", group.color || "#4c8dff");
  el.title = group.name;
  const dot = document.createElement("span");
  dot.className = "group-dot";
  const label = document.createElement("span");
  label.className = "tab-title";
  label.textContent = group.name;
  // The badge is always there and only shown while the group is closed: adding and
  // removing it would pop, and the chip would jump as the strip reflows around it.
  const count = document.createElement("span");
  count.className = "group-count" + (group.collapsed ? " on" : "");
  count.textContent = String(group.members.length);
  el.append(dot, label, count);
  el.addEventListener("click", () => act("group_toggle", { id: group.id }));
  el.addEventListener("contextmenu", (event) => {
    event.preventDefault();
    event.stopPropagation();
    openGroupMenu(group, event.clientX, event.clientY);
  });
  el.addEventListener("dragover", (event) => {
    if (!dragging) return;
    event.preventDefault();
    el.classList.add("drop-target");
  });
  el.addEventListener("dragleave", () => el.classList.remove("drop-target"));
  el.addEventListener("drop", (event) => {
    event.preventDefault();
    el.classList.remove("drop-target");
    if (!dragging) return;
    act("group_add", { id: dragging, groupId: group.id });
  });
  return el;
}

let press = null;
/// The element waiting for the pointer to move far enough to become a drag.
///
/// Kept apart from `press` because `press` is what the drag machinery reads, and the capture
/// has to be taken one step earlier - on the move that proves this is a drag at all.
let pressPointer = null;

/// Takes the pointer capture for a press that has turned into a drag.
///
/// Called from the move handler, never from the press: a capture retargets the following
/// events to this element, and taking it on the press is what stopped a double click from
/// being composed at all.
function capturePointerIfDragging() {
  if (!pressPointer) return;
  const { el, pointerId } = pressPointer;
  pressPointer = null;
  try {
    el.setPointerCapture(pointerId);
  } catch {
    // Best effort: without it the drag simply stops at the edge of the strip.
  }
}

function clearDropTargets() {
  for (const pill of tabStrip.querySelectorAll(".drop-target")) {
    pill.classList.remove("drop-target");
  }
}

function beginTabDrag(id, x, y) {
  press = { id, x, y, moved: false };
  const tab = tabNodes.get(id);
  if (!tab) return;
  tab.classList.add("pressing");
}

function onDragMove(event) {
  if (!press) return;
  if (!press.moved) {
    if (Math.abs(event.clientX - press.x) + Math.abs(event.clientY - press.y) < 6) return;
    press.moved = true;
    // Now it is a drag, and now the pointer is worth capturing.
    capturePointerIfDragging();
    invoke("ui_log", { message: "tab drag start " + press.id }).catch(() => {});
    clearTimeout(hoverThumb);
    const source = tabNodes.get(press.id);
    if (source) {
      source.classList.remove("pressing");
      source.classList.add("dragging");
    }
    document.body.classList.add("tab-dragging");
  }
  clearDropTargets();
  const under = document
    .elementFromPoint(event.clientX, event.clientY)
    ?.closest(".tab, .group-chip");
  if (!under || under.dataset.tab === undefined && !under.dataset.group) return;
  if (under.dataset.tab === press.id) return;
  under.classList.add("drop-target");
}

/**
 * The slot in the strip that a pointer position asks for, as an index in the list as it
 * stands.
 *
 * One rule for every drop: a tab's left half means "before this one", its right half means
 * "after it". This used to be two rules - the gap between tabs was measured against each
 * pill's midpoint, while a drop onto a tab used that tab's own index outright - so the same
 * gesture landed one slot apart depending on whether the pointer was over a tab or between
 * two of them.
 *
 * The answer is an index in the *current* list. `move_tab` takes the dragged tab out
 * first, so a slot to its right has shifted one to the left by then; that correction is
 * `slotAfterRemoving`, which every caller applies.
 */
function slotUnder(clientX) {
  for (const pill of tabStrip.querySelectorAll(".tab[data-tab]")) {
    const box = pill.getBoundingClientRect();
    if (clientX < box.left + box.width / 2) {
      const index = tabs.findIndex((tab) => tab.id === pill.dataset.tab);
      if (index >= 0) return index;
      break;
    }
  }
  return tabs.length;
}

/**
 * The same slot, expressed for a list the dragged tab has already left.
 *
 * The backend removes the dragged tab and then inserts, so every slot after it is one
 * lower by then. Without this a drag to the right landed a position too far - which is
 * exactly the off-by-one the gap path had already been fixed for, while the drop-on-a-tab
 * path had not.
 */
function slotAfterRemoving(slot, from) {
  return slot > from ? slot - 1 : slot;
}

function onDragEnd(event) {
  const held = press;
  press = null;
  document.body.classList.remove("tab-dragging");
  if (!held) return;
  const source = tabNodes.get(held.id);
  if (source) source.classList.remove("dragging", "pressing");
  clearDropTargets();
  if (!held.moved) return;
  const under = document
    .elementFromPoint(event.clientX, event.clientY)
    ?.closest(".tab, .group-chip");
  if (!under) {
    const strip = tabStrip.getBoundingClientRect();
    const outside =
      event.clientY - strip.bottom > 24 ||
      event.clientY < strip.top - 24 ||
      event.clientX < strip.left - 60 ||
      event.clientX > strip.right + 60;
    if (outside) {
      // The last tab of a window stays where it is: dragging it out would leave an
      // empty window behind, so the gesture is refused before it reaches the backend.
      if (tabs.length < 2) return;
      act("tab_pop_out", { id: held.id, x: event.screenX, y: event.screenY });
      return;
    }
    const slot = slotUnder(event.clientX);
    const current = tabs.findIndex((tab) => tab.id === held.id);
    const to = slotAfterRemoving(slot, current);
    if (to !== current) act("tab_move", { id: held.id, to });
    return;
  }
  if (under.dataset.group) {
    act("group_add", { id: held.id, groupId: under.dataset.group });
    return;
  }
  const target = under.dataset.tab;
  if (!target || target === held.id) return;
  // The same slot rule as a drop between tabs: over the left half of the target means
  // "before it", over the right half means "after it". Only the intent differs; the index
  // arithmetic is shared, which is what keeps the two paths from drifting apart again.
  const over = under.getBoundingClientRect();
  const before = event.clientX < over.left + over.width / 2;
  const targetAt = tabs.findIndex((item) => item.id === target);
  if (targetAt < 0) return;
  const current = tabs.findIndex((tab) => tab.id === held.id);
  const slot = before ? targetAt : targetAt + 1;
  const to = slotAfterRemoving(slot, current);
  invoke("ui_log", {
    message: `tab drag: ${held.id} -> ${target} at ${to}`,
  }).catch(() => {});
  if (to !== current) act("tab_move", { id: held.id, to });
}

document.addEventListener("mousemove", onDragMove);
document.addEventListener("mouseup", onDragEnd);

/** Redraws the inside of a tab, keeping the element itself so drag and clicks live on. */
/// What the speaker on a tab does when it is clicked.
///
/// Two answers, and the setting picks: silence the tab without leaving the page, or go to
/// the tab that is making the noise. The second is what a reader wants when a video started
/// in a tab they are not looking at; the first is what the icon looks like it does.
function audioClick(id) {
  if ((settings.tab_audio_click || "mute") === "activate") {
    if (id !== selected) act("tab_select", { id });
    return;
  }
  act("tab_mute", { id, muted: !Boolean(tabById(id).muted) });
}

/// Draws one tab, reusing the nodes it already has.
///
/// Rebuilding the children on every update is what stopped a double click from closing a
/// tab, and the reason is not obvious: `dblclick` is composed only when both presses land on
/// the same element, and the first press of a double click selects the tab, which comes back
/// as `tabs:changed`, which calls this. The old version replaced every child node here, so
/// the second press landed on a node that had not existed a moment earlier and the browser
/// never composed the event at all. Updating in place leaves the element the pointer is over
/// exactly where it was.
///
/// Each part is found by its class rather than remembered in a closure, because the element
/// outlives several themes and several settings that add or remove the speaker badge.
function fillTab(el, tab) {
  el.dataset.tab = tab.id;
  const classes = ["tab"];
  if (tab.id === selected) classes.push("active");
  if (!tab.alive && settings.mark_suspended !== false) classes.push("suspended");
  if (tab.incognito) classes.push("incognito");
  if (tab.pinned) classes.push("pinned");
  if (isGecko(tab.id)) classes.push("gecko");
  el.className = classes.join(" ");
  const group = groupOf(tab.id);
  el.style.setProperty("--group", group ? group.color || "#4c8dff" : "transparent");
  if (settings.tab_hover_preview) {
    el.setAttribute("aria-label", tab.title || tab.url);
    el.removeAttribute("title");
  } else {
    el.title = tab.alive ? tab.url : tab.url + "\n" + t("Suspended to save memory");
  }

  // --- the title ---------------------------------------------------------
  let label = el.querySelector(".tab-title");
  if (!label) {
    label = document.createElement("span");
    label.className = "tab-title";
  }
  const wanted = tab.title || t(tab.incognito ? "Incognito" : isGecko(tab.id) ? "Gecko view" : "New tab");
  if (label.textContent !== wanted) label.textContent = wanted;

  // --- the close button --------------------------------------------------
  let close = el.querySelector(".tab-close");
  if (!close) {
    close = document.createElement("button");
    close.className = "tab-close";
    close.textContent = "x";
    close.title = t("Close tab");
    close.addEventListener("mousedown", (event) => event.stopPropagation());
    close.addEventListener("click", (event) => {
      event.stopPropagation();
      // A tab the backend refuses to close (pinning, a warning setting) has to say why
      // instead of leaving a rejected promise in the log.
      act("tab_close", { id: tab.id });
    });
  }

  // --- the speaker -------------------------------------------------------
  // A tab making noise says so, and the badge silences it without switching to it. A muted
  // tab keeps the badge even in silence: otherwise there is no way to unmute it again from
  // the strip. Both states come from the Rust poller's cache, so drawing costs nothing.
  const speaking = Boolean(tab.playing);
  const silenced = Boolean(tab.muted);
  let audio = el.querySelector(".tab-audio");
  if (speaking || silenced) {
    if (!audio) {
      audio = document.createElement("button");
      audio.className = "tab-audio";
      audio.tabIndex = -1;
      audio.addEventListener("mousedown", (event) => event.stopPropagation());
      audio.addEventListener("click", (event) => {
        event.stopPropagation();
        audioClick(tab.id);
      });
    }
    audio.className = "tab-audio" + (silenced ? " is-muted" : "");
    audio.textContent = silenced ? "\u{1F507}" : "\u{1F50A}";
    audio.title = t(silenced ? "Unmute tab" : "Mute tab");
  } else if (audio) {
    audio.remove();
    audio = null;
  }

  // --- the icon ----------------------------------------------------------
  const iconUrl = String(tab.icon || "");
  const looksReal =
    (iconUrl.startsWith("data:image/") && iconUrl.length > 64) ||
    iconUrl.startsWith("http://") ||
    iconUrl.startsWith("https://");
  const hasIcon = looksReal && !tab.loading;
  const wantedIconClass = tab.loading ? "tab-icon spinner" : "tab-icon";
  let icon = el.querySelector(".tab-icon");
  if (!icon) {
    icon = document.createElement(hasIcon ? "img" : "span");
    icon.className = wantedIconClass;
  }
  if (icon.tagName === "IMG" && !hasIcon) {
    // A picture that stopped being one: the loading spinner and the letter both need a span.
    const replacement = document.createElement("span");
    replacement.className = wantedIconClass;
    icon.replaceWith(replacement);
    icon = replacement;
  } else if (icon.tagName === "SPAN" && hasIcon) {
    const replacement = document.createElement("img");
    replacement.className = wantedIconClass;
    replacement.alt = "";
    replacement.addEventListener("error", () => {
      const fallback = document.createElement("span");
      fallback.className = "tab-icon";
      replacement.replaceWith(fallback);
    });
    icon.replaceWith(replacement);
    icon = replacement;
  }
  icon.className = wantedIconClass;
  if (hasIcon && icon.src !== tab.icon) icon.src = tab.icon;
  if (!hasIcon) icon.textContent = isGecko(tab.id) && !tab.loading ? "G" : "";

  // --- the pin -----------------------------------------------------------
  let pin = el.querySelector(".tab-pin");
  if (tab.pinned) {
    if (!pin) {
      pin = document.createElement("span");
      pin.className = "tab-pin";
      pin.textContent = "\u25C6";
      pin.title = t("Pinned");
    }
  } else if (pin) {
    pin.remove();
    pin = null;
  }

  // --- the order ---------------------------------------------------------
  // The nodes are moved rather than replaced, and each is put in its place only if it is not
  // already there: an `append` of a node that is already the last child still counts as a
  // move, and a move between the two halves of a double click is enough to lose the event.
  const wanted_nodes = [icon, label];
  if (audio) wanted_nodes.push(audio);
  if (tab.pinned && pin) wanted_nodes.push(pin);
  else if (settings.tab_show_close !== false) wanted_nodes.push(close);
  wanted_nodes.forEach((node, index) => {
    if (el.children[index] !== node) el.insertBefore(node, el.children[index] || null);
  });
  while (el.children.length > wanted_nodes.length) el.lastElementChild.remove();
}

/** Milliseconds of stillness before the card appears. */
const HOVER_DELAY = 650;

/// Closes the hover card and invalidates a `thumb_show` that is still in flight.
function closeThumb() {
  hoverSeq += 1;
  clearTimeout(hoverThumb);
  hoverThumb = null;
  if (thumbOpen) {
    thumbOpen = false;
    invoke("overlay_close").catch(() => {});
  }
}

/**
 * Waits for the pointer to stop before opening the card.
 *
 * Every movement restarts the wait, so crossing the strip to reach another tab never
 * pops anything, while resting on one does - the timer measures stillness, not presence.
 * The earlier version cancelled on any movement past a few pixels, which a normal mouse
 * produces just by arriving on a tab, so the card never came up at all.
 */
function armHover(id, el) {
  if (groupMenuOpen) {
    if (Date.now() < groupMenuUntil) return;
    groupMenuOpen = false;
  }
  clearTimeout(hoverThumb);
  const seq = ++hoverSeq;
  hoverThumb = setTimeout(async () => {
    hoverThumb = null;
    if (seq !== hoverSeq || !settings.tab_hover_preview) return;
    const box = el.getBoundingClientRect();
    const shown = await invoke("thumb_show", {
      id,
      x: box.left + box.width / 2,
    }).catch(() => false);
    // The pointer may have left, or the setting been turned off, while `thumb_show` was on
    // its way to the backend; the card that just opened then has to be taken back down.
    if (!shown) return;
    if (seq !== hoverSeq || !settings.tab_hover_preview) {
      invoke("overlay_close").catch(() => {});
      return;
    }
    thumbOpen = true;
  }, HOVER_DELAY);
}

/// The hover preview card, handled on the strip so the setting reaches the tabs that
/// already exist - not only the ones opened after it was turned on.
///
/// The wait restarts on every move, so resting on a tab shows the card and crossing the
/// strip does not. Leaving the tab or the strip closes it at once.
function watchHoverPreview() {
  tabStrip.addEventListener("mousemove", (event) => {
    const el = settings.tab_hover_preview && event.target.closest
      ? event.target.closest(".tab[data-tab]")
      : null;
    if (!el) {
      closeThumb();
      return;
    }
    armHover(el.dataset.tab, el);
  });
  tabStrip.addEventListener("mouseleave", closeThumb);
}

/** Wires the handlers a tab element keeps for its whole life. */
function wireTab(el, id) {
  el.draggable = false;
  el.addEventListener("dragstart", (event) => event.preventDefault());
  el.addEventListener("mousedown", (event) => {
    if (event.target.closest("button")) return;
    clearTimeout(hoverThumb);
    hoverSeq += 1;
    act("tab_select", { id });
  });
  el.addEventListener("dblclick", (event) => {
    if (settings.tab_double_click_close === false) return;
    event.preventDefault();
    act("tab_close", { id });
  });
  el.addEventListener("auxclick", (event) => {
    if (event.button !== 1) return;
    event.preventDefault();
    // What a middle click on a tab does. It used to pin, unconditionally, which is what the
    // new row's default of "close" overrides - pinning is still reachable from the tab's own
    // menu, and a reader who wants it back can pick it in the settings.
    switch (settings.tab_middle_click || "close") {
      case "reload": {
        // `tab_nav` acts on the selected tab, so a reload of some other tab is a select
        // followed by a reload. Asking for the reload of a tab the reader is not on is a
        // request to look at it, which is what selecting it does.
        const tab = tabById(id);
        if (tab.id === selected) {
          act("tab_nav", { action: "reload" });
        } else if (tab.id) {
          act("tab_select", { id }).then(() => act("tab_nav", { action: "reload" }));
        }
        break;
      }
      case "nothing":
        break;
      default:
        act("tab_close", { id });
    }
  });
  el.addEventListener("contextmenu", (event) => {
    event.preventDefault();
    event.stopPropagation();
    // A right click closes, unless Shift is held: the menu is still one key away, which is
    // what the row in the settings says. A pinned tab that was told to close only from its
    // menu always gets the menu - that is the whole point of the setting.
    const pinned = tabById(id).pinned;
    if (settings.tab_right_click_close && !event.shiftKey) {
      if (pinned && settings.tab_pinned_menu_only) {
        act("tab_menu", { id, x: event.clientX, y: event.clientY });
        return;
      }
      act("tab_close", { id });
      return;
    }
    act("tab_menu", { id, x: event.clientX, y: event.clientY });
  });
  el.addEventListener("mousedown", (event) => {
    if (event.button !== 0 || event.target.closest("button")) return;
    beginTabDrag(id, event.clientX, event.clientY);
  });
  el.addEventListener("pointerdown", (event) => {
    if (event.button !== 0) return;
    // A press on the close button is a click, not a drag: capturing the pointer here
    // would send that click to the tab instead of the button and swallow the close.
    if (event.target && event.target.closest && event.target.closest("button")) return;
    // The capture is taken when the pointer actually moves, not on the press.
    //
    // `setPointerCapture` retargets every following event to the capturing element, which
    // includes the second press of a double click: the two clicks no longer land on the
    // same target, so the browser never composes a `dblclick` and double-click-to-close
    // stops working. Pressing without moving has to stay an ordinary click.
    pressPointer = { el, pointerId: event.pointerId };
  });
}

/// Activates a tab the pointer has rested on, when the settings ask for it.
///
/// Listened for on the strip rather than on each tab: a tab element is made once and lives
/// as long as the tab, so a handler bound inside `wireTab` would never see a setting that
/// was turned on afterwards. The delay restarts on every move, so arriving on a tab is not
/// the same as resting there.
let hoverActivateTimer = null;
let hoverActivateId = null;
function watchHoverActivate() {
  const stop = () => {
    clearTimeout(hoverActivateTimer);
    hoverActivateTimer = null;
    hoverActivateId = null;
  };
  const start = (el) => {
    const id = el.dataset.tab;
    const delay = Number(settings.tab_hover_activate);
    if (!id || !(delay > 0)) return;
    if (id === selected) return;
    stop();
    hoverActivateId = id;
    hoverActivateTimer = setTimeout(() => {
      hoverActivateTimer = null;
      const target = hoverActivateId;
      hoverActivateId = null;
      // Confirmed once more at the moment it fires: the pointer may have left, or the tab may
      // have gone, during the wait.
      if (target && target !== selected) act("tab_select", { id: target });
    }, delay);
  };

  tabStrip.addEventListener("mouseover", (event) => {
    const el = event.target.closest ? event.target.closest(".tab") : null;
    if (!el) {
      stop();
      return;
    }
    // A move inside the same tab only restarts a wait that is actually running.
    if (hoverActivateTimer && hoverActivateId === el.dataset.tab) return;
    start(el);
  });
  tabStrip.addEventListener("mousemove", (event) => {
    const el = event.target.closest ? event.target.closest(".tab") : null;
    if (el && el.dataset.tab === hoverActivateId) return;
    if (!el) stop();
    else start(el);
  });
  tabStrip.addEventListener("mouseleave", stop);
}


/** 110ms of fade for a tab that has just appeared. */
function enterStrip(el) {
  if (!el.animate) return;
  el.animate([{ opacity: 0, transform: "translateY(-3px)" }, { opacity: 1, transform: "none" }], {
    duration: 110,
    easing: "ease-out",
  });
}

/** The same in reverse, then the element leaves the document. */
function leaveStrip(el) {
  if (!el.animate) {
    el.remove();
    return;
  }
  const done = el.animate([{ opacity: 1 }, { opacity: 0 }], {
    duration: 100,
    easing: "ease-in",
  });
  done.finished.then(() => el.remove()).catch(() => el.remove());
}

let progressWasOn = false;

/** The bar under the address row, and the reload button that becomes a stop. */
function syncLoading() {
  const active = tabs.find((tab) => tab.id === selected);
  const loading = Boolean(active && active.loading);
  const bar = document.getElementById("progress");
  if (bar) bar.classList.toggle("on", loading);
  if (loading) progressWasOn = true;
  const reload = document.querySelector('[data-nav="reload"], [data-nav="stop"]');
  if (reload) {
    reload.dataset.nav = loading ? "stop" : "reload";
    // The button carries an svg, so its state is a class the stylesheet draws rather than a
    // glyph replaced in the markup: setting `textContent` here would delete the icon.
    reload.classList.toggle("is-stop", loading);
    reload.title = loading ? t("Stop loading") : t("Reload");
  }
}

/**
 * Slides the tabs that a re-render moved, so a collapse, a close or a reorder is not a jump.
 *
 * The strip is rebuilt by moving the same elements around, which the browser does in one
 * paint: nothing can be transitioned between "before" and "after" unless the distance is
 * turned into a transform first. `before` holds where each element sat, so this plays the
 * difference back, and clears it again, so a leftover transform can never outlive a frame.
 */
function slideFrom(before) {
  if (document.body.classList.contains("tab-dragging")) return;
  if (window.matchMedia && window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;
  const moves = [];
  for (const [key, el] of tabNodes) {
    const was = before.get(key);
    if (was === undefined) continue;
    const dx = was - el.getBoundingClientRect().left;
    if (Math.abs(dx) < 1) continue;
    el.style.transition = "none";
    el.style.transform = `translateX(${dx}px)`;
    moves.push(el);
  }
  if (!moves.length) return;
  // Read something back to commit that start state. Without it both writes land in the
  // same style pass, the browser only keeps the last one, and there is no distance left
  // to animate over - which looks exactly like the animation never ran.
  void document.body.offsetWidth;
  for (const el of moves) {
    // Kept in step with the two group transitions in style.css: a collapse moves the tabs
    // and the chip at once, and different durations make it look like two events.
    el.style.transition = "transform 240ms ease";
    el.style.transform = "";
    el.addEventListener("transitionend", () => { el.style.transition = ""; }, { once: true });
  }
}

/** What the strip held last time, to tell a reorder from a repaint. */
let stripSignature = "";

function renderTabs() {
  const order = [];
  const placed = new Set();
  for (const tab of tabs) {
    if (placed.has(tab.id)) continue;
    const group = groupOf(tab.id);
    if (!group) {
      order.push({ kind: "tab", id: tab.id });
      placed.add(tab.id);
      continue;
    }
    if (placed.has(group.id)) continue;
    placed.add(group.id);
    order.push({ kind: "group", id: group.id });
    if (!group.collapsed) {
      for (const member of group.members) {
        if (placed.has(member)) continue;
        placed.add(member);
        order.push({ kind: "tab", id: member });
      }
    }
  }

  // Only a different order can have moved anything, and measuring is the expensive part of
  // this function: it forces a layout. Switching tabs changes what is inside them, not
  // where they are, which is the common case; a reorder, a collapse or a close is not.
  const signature = order.map((item) => item.kind + ":" + item.id).join("|");
  const moved = signature !== stripSignature;
  stripSignature = signature;

  // Where every live element sits before the list is rebuilt under it, with any animation
  // from last time cleared first.
  const before = new Map();
  for (const [key, el] of tabNodes) {
    el.style.transition = "";
    el.style.transform = "";
    if (moved) before.set(key, el.getBoundingClientRect().left);
  }

  const keep = new Set();
  // Where the loop is in the strip. The elements are placed by position and moved only when
  // they are not already there - see `placeInStrip` for why an unnecessary move matters.
  let slot = 0;
  for (const item of order) {
    if (item.kind === "group") {
      const group = groupById(item.id);
      if (!group) continue;
      const key = "group:" + group.id;
      keep.add(key);
      let el = tabNodes.get(key);
      if (!el) {
        el = groupChip(group);
        tabNodes.set(key, el);
      } else {
        el.className = "tab group-chip" + (group.collapsed ? " closed" : "");
        el.style.setProperty("--group", group.color || "#4c8dff");
        const title = el.querySelector(".tab-title");
        if (title) title.textContent = group.name;
        const count = el.querySelector(".group-count");
        if (count) {
          count.textContent = String(group.members.length);
          count.classList.toggle("on", group.collapsed);
        }
      }
      placeInStrip(el, slot);
      slot += 1;
      continue;
    }

    const tab = tabs.find((entry) => entry.id === item.id);
    if (!tab) continue;
    keep.add(tab.id);
    let el = tabNodes.get(tab.id);
    if (!el) {
      el = document.createElement("div");
      wireTab(el, tab.id);
      tabNodes.set(tab.id, el);
      enterStrip(el);
    }
    fillTab(el, tab);
    placeInStrip(el, slot);
    slot += 1;
  }

  syncStripScroll();
  syncLoading();

  for (const [key, el] of tabNodes) {
    if (keep.has(key)) continue;
    if (key.startsWith("group:")) {
      const group = groupById(key.slice(6));
      if (!group) {
        el.remove();
        tabNodes.delete(key);
      }
      continue;
    }
    if (!tabs.some((tab) => tab.id === key)) {
      leaveStrip(el);
      tabNodes.delete(key);
      continue;
    }
    // A live tab that is not in the order is a member of a collapsed group. Its element used
    // to stay in the strip wherever it happened to be, so collapsing a group left on screen
    // the very tabs it was meant to hide. The node stays in `tabNodes`, so expanding the
    // group puts the same element back, handlers and all, through `placeInStrip`.
    el.remove();
  }

  if (moved) slideFrom(before);
}

let translateOn = false;

async function runTranslate() {
  try {
    await invoke("translate_page_inplace");
    for (let attempt = 0; attempt < 40; attempt++) {
      await new Promise((resolve) => setTimeout(resolve, 400));
      const [count, error] = await invoke("translate_status");
      if (error) return false;
      if (count > 0) return true;
    }
    return false;
  } catch (failure) {
    fail(failure);
    return null;
  }
}

async function toggleTranslate() {
  // A translation takes seconds to finish and the button stays live meanwhile, so a second
  // press used to start a second one over the first: two runs writing the same page, and the
  // first one's answer deciding the toolbar. While one is in flight the button means nothing.
  if (!selected || toggleTranslate.busy) return;
  toggleTranslate.busy = true;
  try {
    const already = await invoke("translate_state").catch(() => false);
    if (already) {
      try {
        await invoke("translate_restore");
      } catch (failure) {
        fail(failure);
        return;
      }
      translateOn = false;
      renderToolbar(currentExtensions);
      return;
    }

    let started = await runTranslate();
    if (started === null) return;
    if (!started) {
      await new Promise((resolve) => setTimeout(resolve, 700));
      started = await runTranslate();
      if (started === null) return;
    }
    translateOn = started;
    translateOn = await invoke("translate_state").catch(() => translateOn);
    renderToolbar(currentExtensions);
  } finally {
    toggleTranslate.busy = false;
  }
}

function openSearchPanel(kind) {
  const width = 560;
  const x = Math.max(8, Math.round((window.innerWidth - width) / 2));
  act("overlay_open_at", { kind, x, y: 64 });
}

function openPalette() {
  openSearchPanel("palette");
}

function openTabSearch() {
  openSearchPanel("tab_search");
}

const audioState = {};

/// Forgets the audio state of tabs that are gone. Tab ids are never reused, so without this
/// every tab that ever played anything stayed in the table for as long as the window lived.
function pruneAudio(state, liveIds) {
  for (const id of Object.keys(state)) {
    if (!liveIds.has(id)) delete state[id];
  }
}

async function takeScreenshot() {
  try {
    const path = await invoke("tab_screenshot");
    const name = String(path).split(/[\\/]/).pop();
    showToast(t("Screenshot saved") + ": " + name);
  } catch (error) {
    showToast(String(error));
  }
}

const TOOLBAR_ITEMS = {
  home: { glyph: "\u2302", label: "Home", where: "outside", run: () => invoke("shortcut", { action: "open_home" }) },
  mute: { glyph: "\u{1F508}", label: "Mute tab", where: "outside", run: () => invoke("tab_mute") },
  shot: { glyph: "\u{1F4F7}", label: "Take a screenshot", where: "outside", run: () => takeScreenshot() },
  reopen: { glyph: "\u21ba", label: "Reopen closed tab", where: "outside", run: () => invoke("shortcut", { action: "reopen_tab" }) },
  translate: { glyph: "\u6587", label: "Translate this page", where: "inside", run: () => toggleTranslate() },
  zoom: {
    glyph: "\u2315",
    label: "Zoom",
    where: "inside",
    run: (button) => {
      const box = button.getBoundingClientRect();
      // The panel centers on the control it belongs to.
      return invoke("overlay_toggle", {
        kind: "zoom",
        x: Math.round(box.left + box.width / 2),
        y: Math.round(box.bottom + 4),
      });
    },
  },
  find: { glyph: "\u2315", label: "Find in page", where: "outside", run: () => invoke("overlay_toggle", { kind: "find" }) },
  bookmark: { glyph: "\u2606", label: "Bookmark this page", where: "inside", run: () => invoke("bookmark_toggle") },
  extensions: { glyph: "\u25a4", label: "Extensions", where: "outside", run: () => invoke("overlay_open", { kind: "app_menu&page=extensions" }) },
  downloads: { glyph: "\u2193", label: "Downloads", where: "outside", run: () => invoke("open_dir", { which: "downloads" }) },
};

let currentExtensions = [];

async function renderToolbar(extensions) {
  if (extensions) currentExtensions = extensions;
  const saved = new Set(
    ((await invoke("bookmark_list").catch(() => [])) || []).map((item) => item.url),
  );
  const active = tabs.find((tab) => tab.id === selected);
  const bookmarked = active ? saved.has(active.url) : false;

  const inside = document.getElementById("url-actions");
  const outside = document.getElementById("toolbar");
  const inner = [];
  const outer = [];

  const order = (settings.toolbar && settings.toolbar.length
    ? settings.toolbar
    : ["translate", "zoom", "bookmark", "extensions", "downloads"]);
  for (const id of order) {
    if (!(settings.toolbar || []).includes(id)) continue;
    const spec = TOOLBAR_ITEMS[id];
    if (!spec) continue;
    const button = document.createElement("button");
    button.className = spec.where === "inside" ? "url-action" : "tool-btn";
    button.title = spec.label;
    if (id === "translate") {
      const on = translateOn;
      button.textContent = spec.glyph;
      button.title = t(on ? "Show original" : spec.label);
      button.classList.toggle("is-on", Boolean(on));
    } else if (id === "bookmark") {
      button.textContent = bookmarked ? "\u2605" : "\u2606";
    } else if (id === "zoom") {
      // The button keeps its icon: the level belongs in the panel and the tooltip.
      const level = await invoke("zoom_get").catch(() => 1);
      button.textContent = spec.glyph;
      button.title = `${t("Zoom")} ${Math.round(level * 100)}%`;
    } else if (id === "mute") {
      const now = audioState[selected] || { playing: false, muted: false };
      button.textContent = now.muted ? "\u{1F507}" : now.playing ? "\u{1F50A}" : "\u{1F508}";
      button.title = t(now.muted ? "Unmute tab" : "Mute tab");
      button.classList.toggle("is-on", Boolean(now.muted));
    } else {
      button.textContent = spec.glyph;
    }
    // The button starts a deliberate action, so a refusal is shown rather than swallowed:
    // a bookmark that cannot be saved and a zoom panel that cannot open both looked like a
    // dead button before.
    button.addEventListener("click", () => spec.run(button).catch((error) => showToast(String(error))));
    (spec.where === "inside" ? inner : outer).push(button);
  }

  const hidden = new Set(settings.hidden_extensions || []);
  // Calls that only refresh one button (translation done, tab loading, audio) leave the
  // argument out; the cached list is what keeps their extension buttons on the strip.
  for (const ext of (currentExtensions || []).filter(
    (item) => item.status === "loaded" && item.icon,
  )) {
    // Either name hides it: the copy name is what this build writes, the display name is what a
    // list from an older build holds. Checking only the display name hid every extension that
    // shared it, not the one the reader chose.
    if (hidden.has(ext.key) || hidden.has(ext.name)) continue;
    const button = document.createElement("button");
    button.className = "tool-btn ext-btn";
    button.title = ext.version ? `${ext.name} ${ext.version}` : ext.name;
    const img = document.createElement("img");
    img.src = ext.icon;
    img.alt = "";
    button.append(img);
    button.addEventListener("click", () =>
      act("overlay_open", { kind: `ext_info&name=${encodeURIComponent(ext.name)}` }),
    );
    outer.unshift(button);
  }

  const weight = (node) => {
    if (node.title === t(TOOLBAR_ITEMS.extensions.label)) return 1;
    if (node.title === t(TOOLBAR_ITEMS.downloads.label)) return 2;
    return 0;
  };
  outer.sort((left, right) => weight(left) - weight(right));
  inside.replaceChildren(...inner);
  outside.hidden = outer.length === 0;
  outside.replaceChildren(...outer);
}


// The whole strip, bookmarks row included: the window reserves this much above the page, and
// this is the only place that knows what the stylesheet actually drew.
//
// Module scope because the row that changes the height most often is the bookmarks bar, and
// every path that shows or hides it - boot, the settings listener, __mixSettingsChanged - ends
// in renderBookmarks. Fitting from there keeps the reported height and the row from
// disagreeing without each caller having to remember; the call used to sit in boot above the
// first render, so it reported a strip that was still missing the row about to appear.
function fitStrip() {
  // Reading the box forces a layout, so this is the height the stylesheet just produced.
  // It only says anything because style.css keeps the body off `height: 100%`; pinned to the
  // viewport this would read back the number it was given and change nothing.
  //
  // Kept to a tenth of a pixel rather than rounded to a whole one. On a display scaled to
  // 125% or 150% the rows land on fractions of a css pixel, and rounding them here decided
  // the strip's height by up to half a pixel in whichever direction the fraction happened
  // to fall - so two machines with the same stylesheet could report different integers.
  const height = Math.round(document.body.getBoundingClientRect().height * 10) / 10;
  if (height > 0) {
    invoke("chrome_fit", { height }).catch((error) => report("chrome fit failed: " + error));
  }
}

function renderBookmarks(list) {
  const bar = document.getElementById("bookmarks");
  const items = list || [];
  // Kept so focus and blur on the address bar can redraw the bar without another round
  // trip to the backend for a list that has not changed.
  lastBookmarks = items;
  // How the bar appears: `bookmark_bar_mode` is "always", "never" or "address". The last one
  // shows it while the address bar has the keyboard, which is when a reader is reaching for
  // something to open; the strip is told to refit either way because the row is part of the
  // chrome height.
  const mode = settings.bookmark_bar_mode || "never";
  const reveals = mode === "address" && urlEditActive;
  // Three ways for the row to be out: the setting keeps it there, the address bar has the
  // keyboard and the setting says so, or the pointer reached the left edge and it slid out.
  // A new tab page may also ask for it, which is the last setting in this group.
  const here = tabById(selected);
  const onBlank = settings.bookmark_bar_newtab && /\/pages\/newtab\.html(?:[?#]|$)/.test(here.url || "");
  bar.hidden = !(mode === "always" || reveals || barRevealed || onBlank);
  fitStrip();
  if (bar.hidden) return;

  // The groups first, when the setting asks for them. A group is a chip that selects its
  // first tab, which is what the strip's own group chip does: reading the same grouping in
  // the bookmarks bar is only useful if picking one goes somewhere.
  const groupChips = settings.groups_in_bookmarks
    ? (groups || []).map((group) => {
        const chip = document.createElement("button");
        chip.className = "bookmark group-chip";
        const name = document.createElement("span");
        name.textContent = group.name || t("Group");
        const tally = document.createElement("span");
        tally.className = "group-count";
        tally.textContent = String((group.members || []).length);
        chip.append(name, tally);
        chip.title = (group.members || []).join("\n");
        chip.addEventListener("click", () => {
          const first = (group.members || [])[0];
          if (first) act("tab_select", { id: first });
        });
        return chip;
      })
    : [];

  // A folder becomes one button that opens its contents, and the pages that are in no
  // folder stay as buttons of their own. The folder's position is the position of its first
  // page, so arranging a bar by dragging still works: the folders and the loose pages are
  // interleaved the way the bookmark list is, not split into two runs.
  const barOrder = [];
  const foldersSeen = new Map();
  items.forEach((bookmark) => {
    const folder = bookmark.folder || "";
    if (!folder) {
      barOrder.push({ kind: "page", bookmark });
      return;
    }
    if (!foldersSeen.has(folder)) {
      foldersSeen.set(folder, []);
      barOrder.push({ kind: "folder", folder, members: foldersSeen.get(folder) });
    }
    foldersSeen.get(folder).push(bookmark);
  });

  bar.replaceChildren(
    ...groupChips,
    ...barOrder.map((entry) => {
      if (entry.kind === "folder") {
        const button = document.createElement("button");
        button.className = "bookmark folder-chip";
        const name = document.createElement("span");
        name.className = "folder-name";
        name.textContent = entry.folder;
        const tally = document.createElement("span");
        tally.className = "folder-count";
        tally.textContent = String(entry.members.length);
        button.append(name, tally);
        button.title = entry.members.map((mark) => mark.title || mark.url).join("\n");
        const cap = Number(settings.bookmark_button_width);
        if (cap > 0) button.style.maxWidth = `${cap}px`;
        button.addEventListener("click", (event) => {
          const box = button.getBoundingClientRect();
          const where = settings.open_bookmark || "foreground";
          act("overlay_open_at", {
            kind:
              "bookmark_menu&folder=" +
              encodeURIComponent(entry.folder) +
              "&where=" +
              encodeURIComponent(where),
            x: Math.round(box.left),
            y: Math.round(box.bottom + 2),
          });
          event.stopPropagation();
        });
        // A folder has no address of its own, so the middle click opens every page in it -
        // which is what the setting says when it is on, and does nothing when it is not.
        button.addEventListener("auxclick", (event) => {
          if (event.button !== 1) return;
          event.preventDefault();
          if (settings.bookmark_folder_middle_click === false) return;
          for (const mark of entry.members) {
            act("tab_new", { url: mark.url, background: true });
          }
        });
        return button;
      }
      const bookmark = entry.bookmark;
      const chip = document.createElement("button");
      chip.className = "bookmark";
      // Icons without names is what a reader wants when the bar holds twenty pages: the
      // button keeps its address in the tooltip, so the name is still one hover away.
      const iconsOnly = Boolean(settings.bookmark_icons_only);
      if (iconsOnly) {
        chip.classList.add("icon-only");
        chip.textContent = "";
        const mark = document.createElement("img");
        mark.className = "fav";
        mark.alt = bookmark.title || bookmark.url;
        if (realIcon(bookmark.icon)) {
          mark.src = bookmark.icon;
        } else {
          // The same fallback the other lists use: the first letter of the site.
          const letter = document.createElement("span");
          letter.className = "bookmark-letter";
          letter.textContent = (hostOf(bookmark.url)[0] || "?").toUpperCase();
          chip.append(letter);
        }
        if (mark.src) chip.append(mark);
      } else {
        chip.textContent = bookmark.title || bookmark.url;
      }
      chip.title = bookmark.title ? `${bookmark.title}\n${bookmark.url}` : bookmark.url;
      // A name longer than the limit is cut by the stylesheet; the limit itself is a
      // setting because a wide screen has room for more of a title than a narrow one.
      const cap = Number(settings.bookmark_button_width);
      if (cap > 0) chip.style.maxWidth = `${cap}px`;
      chip.draggable = true;
      chip.addEventListener("click", () => openBy("open_bookmark", bookmark.url));
      chip.addEventListener("dragstart", (event) => {
        draggingBookmark = bookmark.url;
        event.dataTransfer.effectAllowed = "move";
        event.dataTransfer.setData("text/plain", bookmark.url);
        chip.classList.add("dragging");
      });
      chip.addEventListener("dragend", () => {
        draggingBookmark = null;
        chip.classList.remove("dragging");
      });
      chip.addEventListener("dragover", (event) => {
        if (!draggingBookmark) return;
        event.preventDefault();
        chip.classList.add("drop-target");
      });
      chip.addEventListener("dragleave", () => chip.classList.remove("drop-target"));
      chip.addEventListener("drop", (event) => {
        event.preventDefault();
        chip.classList.remove("drop-target");
        const source = draggingBookmark;
        if (!source || source === bookmark.url) return;
        // The index is the page's position in the bookmark list, not in the bar: a folder
        // stands for several entries, so the two do not line up any more. The backend
        // removes the dragged row before inserting, so a target below it sits one place
        // earlier by then; taking that off lands the page where it was dropped instead of
        // after the target.
        const from = items.findIndex((item) => item.url === source);
        const to = items.indexOf(bookmark);
        if (from < 0 || to < 0) return;
        act("bookmark_move", { from: source, to: from < to ? to - 1 : to });
      });
      return chip;
    }),
  );

  if (!items.length) {
    const hint = document.createElement("span");
    hint.className = "bookmark-hint";
    hint.textContent = t("Drag a link here to bookmark it");
    bar.append(hint);
  }
}

/** True only for an image source that will actually draw something. */
function realIcon(url) {
  const value = String(url || "");
  return (
    (value.startsWith("data:image/") && value.length > 64) ||
    value.startsWith("http://") ||
    value.startsWith("https://")
  );
}

function syncAddressIcon(active) {
  const holder = document.getElementById("url-icon");
  if (!holder) return;
  if (active && realIcon(active.icon)) {
    holder.src = active.icon;
    holder.hidden = false;
  } else {
    holder.removeAttribute("src");
    holder.hidden = true;
  }
}

function prettyUrl(url) {
  const section = url.match(/pages\/([a-z]+)\.html#(.+)$/i);
  if (section) {
    return "mix://" + section[1].toLowerCase();
  }
  const prefix = APP_ORIGIN + "/pages/";
  if (url.startsWith(prefix)) {
    return "mix://" + url.slice(prefix.length).replace(/\.html$/, "");
  }
  if (url === "about:blank") return "";
  return url;
}

function syncUrl() {
  if (document.activeElement === urlInput) return;
  const active = tabs.find((tab) => tab.id === selected);
  const next = active ? prettyUrl(active.url) : "";
  if (urlInput.value !== next) urlInput.value = next;
}

function windowTag() {
  const id = selected || (tabs[0] && tabs[0].id) || "";
  return id.split("-tab-")[0];
}

/// What the toolbar's buttons are drawn from, besides the lists and states that change on
/// events of their own: which tab is on screen, and which address it is at.
///
/// `tabs:changed` arrives for every tab in the window - a title, an icon, a tab opened or
/// closed in the background, and every event of every other window - and none of that
/// changes a single button.
function toolbarKey() {
  const active = tabs.find((tab) => tab.id === selected);
  return (selected || "") + "\n" + (active ? active.url || "" : "");
}

function setTabs(payload) {
  // Every window receives every tab event, so a list that belongs to another window is
  // dropped: drawing it would put another window's tabs in this strip.
  const mine = window.__mixWindow;
  if (payload.window && mine && payload.window !== mine) {
    report("ui tabs ignored " + payload.window + " page=" + PAGE + " own=" + mine);
    return;
  }
  tabs = payload.tabs || [];
  groups = payload.groups || [];
  selected = payload.selected || null;
  pruneAudio(audioState, new Set(tabs.map((tab) => tab.id)));
  try {
    renderTabs();
  } catch (error) {
    reportError("renderTabs", error);
  }
  const active = tabs.find((tab) => tab.id === selected);
  if (active) document.title = active.title || "Mix";
  document.body.classList.toggle("incognito", Boolean(active && active.incognito));
  syncAddressIcon(active);
  syncUrl();
  // The Gecko view reports its page through the tab list rather than through `tab:loading`,
  // and the progress bar has to follow whichever of the two says the selected tab is loading.
  syncLoading();
}

const report = (message) => invoke("ui_log", { message }).catch(() => {});

/// Wraps an async event handler: a rejection inside the handler is reported to the log
/// instead of becoming an unhandled promise the console alone sees.
function guarded(handler) {
  return (...args) => {
    Promise.resolve()
      .then(() => handler(...args))
      .catch((error) => report(`event handler failed: ${error}`));
  };
}

let translateError = "";

function showToast(text) {
  const toast = document.getElementById("toast");
  if (!toast) return;
  toast.textContent = text;
  toast.hidden = false;
  clearTimeout(showToast.timer);
  showToast.timer = setTimeout(() => {
    toast.hidden = true;
  }, 7000);
}

/**
 * Runs a command the reader asked for, and says so when it fails.
 *
 * The chrome's own calls mostly end in `.catch(() => {})`, which is right for the ones that
 * only redraw something - but wrong for the ones the reader started, because the only symptom
 * of a failure is that nothing happens. Dragging a tab into a group, pinning a bookmark or
 * dropping a link on the bar all write something down, so a rejection deserves a word.
 *
 * Silent callers keep using `.catch(() => {})`; this is for the deliberate actions.
 */
function fail(error) {
  const reason = (error && (error.message || error.code)) || String(error);
  report(`action failed: ${reason}`);
  showToast(`${t("That did not work")}: ${t(reason) || reason}`);
  return undefined;
}

function act(command, args) {
  return invoke(command, args).catch(fail);
}

window.__mixTranslateFailed = (message) => {
  translateError = String(message || "failed");
  // A page already in the target language is not a failure; telling the reader it failed
  // sends them looking for a fault in a translation that simply had nothing to do.
  if (translateError === "already in the target language") {
    showToast(t(translateError));
  } else {
    showToast(`${t("Translate failed")}: ${t(translateError)}`);
  }
  renderToolbar(currentExtensions);
};
report("chrome boot v2");
setInterval(() => report("chrome alive"), 60000);

window.__mixUrlAction = (action) => {
  urlInput.focus();
  const selection = urlInput.value.slice(urlInput.selectionStart, urlInput.selectionEnd);
  const place = (text) => {
    urlInput.setRangeText(text, urlInput.selectionStart, urlInput.selectionEnd, "end");
    urlInput.dispatchEvent(new Event("input"));
  };
  if (action === "cut") {
    invoke("clipboard_write", { text: selection })
      .then(() => place(""))
      .catch(fail);
  } else if (action === "copy") {
    invoke("clipboard_write", { text: selection }).catch(fail);
  } else if (action === "paste") {
    invoke("clipboard_read")
      .then((text) => place(text || ""))
      .catch(fail);
  } else if (action === "select-all") {
    urlInput.select();
  }
};

document.addEventListener("contextmenu", (event) => {
  event.preventDefault();
  const inField = event.target === urlInput || Boolean(event.target.closest("#url-wrap"));
  act("chrome_menu", {
    kind: inField ? "url" : "chrome",
    x: event.clientX,
    y: event.clientY,
  });
});

document.addEventListener("mousedown", (event) => {
  if (document.activeElement === urlInput && !event.target.closest("#url-wrap")) {
    urlInput.blur();
    invoke("focus_page").catch(() => {});
  }
});

window.__mixSettingsChanged = async () => {
  settings = (await invoke("settings_get").catch(() => null)) || settings;
  renderToolbar();
  renderBookmarks((await invoke("bookmark_list").catch(() => [])) || []);
};

// A zoom changed from the page (Ctrl and the wheel, Ctrl with + and -) reaches the open
// panel and this strip from the backend. The button carries the level in its tooltip, and
// it used to learn of a change only when something else redrew the toolbar.
window.__mixZoom = () => {
  renderToolbar();
};

async function boot() {
  applyTheme(await invoke("theme_get").catch(() => null));
  settings = (await invoke("settings_get").catch(() => null)) || {};
  setLanguage(settings.language || "en");
  applyStatic();
  // Before the first strip is built: the shape and the minimum width are what the first
  // measurement of that strip depends on.
  applyTabShape();

  // The extension list is read once here, before anything can arrive, because the tab
  // events below redraw the toolbar from the cached list: `ext:changed` is what refreshes it.
  currentExtensions = (await invoke("ext_list").catch(() => [])) || [];

  await listen("tabs:changed", (event) => {
    const before = toolbarKey();
    setTabs(event.payload);
    // Every tab event used to mean four round trips and a rebuilt toolbar: the translation
    // state, the extension list, the bookmarks and the zoom level, for a title that changed
    // on a tab nobody is looking at. Everything the toolbar draws besides the tab on screen
    // and its address has an event of its own (`ext:changed`, `bookmarks:changed`,
    // `translate:done`, `tab:audio`, `settings:changed`, and `__mixZoom` for the wheel), so
    // only those two changing need a redraw here.
    if (toolbarKey() === before) return;
    invoke("translate_state")
      .then((on) => {
        translateOn = Boolean(on);
        renderToolbar();
      })
      .catch(() => {});
  });
  await listen("bookmarks:changed", guarded(async () => {
    renderBookmarks(await invoke("bookmark_list"));
    renderToolbar();
  }));
  await listen("ext:changed", guarded(async () => renderToolbar(await invoke("ext_list"))));
  // Translation can also be started from the app menu, which is a webview of its own: the
  // toolbar has to follow whatever happened over there.
  await listen("translate:done", (event) => {
    const [count, error, tab] = event.payload || [0, null, ""];
    // A background tab finishing must not change the icon of the tab on screen.
    if (!error && (!tab || tab === selected)) translateOn = count > 0;
    renderToolbar();
  });
  await listen("tab:audio", (event) => {
    const payload = event.payload || {};
    if (!payload.id) return;
    audioState[payload.id] = { playing: Boolean(payload.playing), muted: Boolean(payload.muted) };
    renderToolbar();
    // The tab's own badge comes from the same state, so the strip has to be redrawn - and
    // this fires at most twice per tab per song, not on a timer.
    renderTabs();
  });
  await listen("settings:changed", guarded(async () => {
    settings = await invoke("settings_get");
    // The language is a setting like any other: switching it has to reach the strip
    // without a restart.
    setLanguage(settings.language || "en");
    applyStatic();
    applyThemeMode(settings.theme_mode || "dark");
    // Turning the preview off has to take down a card that is already open or waiting.
    if (!settings.tab_hover_preview) closeThumb();
    // Before the tabs are rebuilt, so the new shape and width are already in place when the
    // first element measures itself.
    applyTabShape();
    renderTabs();
    renderBookmarks(await invoke("bookmark_list"));
    renderToolbar();
    // No fitStrip() here: renderBookmarks above does it, because the bookmarks row is the one
    // part of the strip a setting can add or remove.
  }));
  await listen("tab:loading", (event) => {
    const tab = tabs.find((item) => item.id === event.payload.id);
    if (!tab) return;
    tab.loading = event.payload.loading;
    renderTabs();
    if (tab.id !== selected) return;
    syncLoading();
    if (event.payload.loading) {
      // A new document starts untranslated; the toolbar follows what the backend now says
      // instead of keeping the previous page's lit icon.
      invoke("translate_state")
        .then((on) => {
          translateOn = Boolean(on);
          renderToolbar();
        })
        .catch(() => {});
    }
  });
  await listen("tab:icon", (event) => {
    const tab = tabs.find((item) => item.id === event.payload.id);
    if (!tab) return;
    tab.icon = event.payload.icon;
    renderTabs();
    syncAddressIcon(tabs.find((item) => item.id === selected));
  });
  await listen("tab:title", (event) => {
    const tab = tabs.find((item) => item.id === event.payload.id);
    if (!tab) return;
    tab.title = event.payload.title;
    renderTabs();
    if (tab.id === selected) document.title = tab.title || "Mix";
  });
  await listen("tab:url", (event) => {
    const tab = tabs.find((item) => item.id === event.payload.id);
    if (!tab) return;
    tab.url = event.payload.url;
    if (tab.id === selected) syncUrl();
  });
  await listen("theme:changed", (event) => applyTheme(event.payload));
  await listen("download:changed", (event) => renderDownloads(event.payload));
  setTabs((await invoke("tab_list").catch(() => null)) || {});

  applyThemeMode(settings.theme_mode || "dark");
  const scheme = window.matchMedia && window.matchMedia("(prefers-color-scheme: light)");
  if (scheme && scheme.addEventListener) {
    scheme.addEventListener("change", () => {
      if ((settings.theme_mode || "dark") === "system") applyThemeMode("system");
    });
  }

  window.addEventListener("resize", fitStrip);
  report(`boot tabs=${tabs.length} selected=${selected}`);

  await listen("ui:palette", () => openPalette());
  await listen("ui:tab-search", () => openTabSearch());
  await listen("ui:new-tab", guarded(() => invoke("tab_new", {})));
  await listen("page:fullscreen", () => {
    // The strip is gone, so the toast is the only place this can be said.
    showToast(t("Press Esc or F11 to leave fullscreen"));
  });
  await listen("bar:reveal", (event) => {
    const payload = event.payload || {};
    onBarReveal(Boolean(payload.inside), Number(payload.delay) || 0);
  });
  await listen("video:pip", () => {
    // The small window is the platform's; the browser can only say that it opened, so that a
    // video which has gone quiet in its tab is not mistaken for one that stopped.
    showToast(t("The video is now in picture-in-picture"));
  });
  await listen("ui:open-url", (event) => {
    const url = event.payload;
    // A page chooses the address of a popup, so only the web and the app's own pages are
    // opened here. The backend already turns the others away; this is the second lock, and
    // the log line says what was refused when a site then reports that nothing happened.
    if (!isOpenableUrl(url)) {
      report("ui open-url ignored: " + String(url).slice(0, 200));
      return;
    }
    // A link opened from a tab that is still on the new tab page belongs in that tab: the
    // page was opened to be used, and leaving an empty new tab behind is what a reader
    // notices. `tab_reuse_blank` turns that off for anyone who wants a new tab every time.
    const here = tabById(selected);
    const blank =
      settings.tab_reuse_blank !== false &&
      (!here.id || /\/pages\/newtab\.html(?:[?#]|$)/.test(here.url || ""));
    if (blank && here.id) {
      act("tab_navigate", { url });
      return;
    }
    act("tab_new", { url });
  });
  await listen("url:commit", () => {
    commitAddress(urlInput.value);
    urlInput.blur();
  });
  await listen("url:cancel", () => {
    syncUrl();
    urlInput.blur();
  });
  await listen("ui:focus-url", () => {
    urlInput.focus();
    urlInput.select();
    if (typeof feedSuggest === "function") feedSuggest(urlInput.value);
  });
  const bar = document.getElementById("bookmarks");
  bar.addEventListener("dragover", (event) => {
    event.preventDefault();
    bar.classList.add("drop-target");
  });
  bar.addEventListener("dragleave", () => bar.classList.remove("drop-target"));
  bar.addEventListener("drop", (event) => {
    event.preventDefault();
    bar.classList.remove("drop-target");
    const url = event.dataTransfer.getData("text/plain");
    if (!url || !url.startsWith("http")) return;
    act("bookmark_add", { url, title: url });
  });

  renderDownloads((await invoke("download_list").catch(() => [])) || [], false);
  // The extension list was read above, before the listeners: `ext:changed` is what refreshes it.
  renderToolbar();
  renderBookmarks((await invoke("bookmark_list").catch(() => [])) || []);

  for (const button of document.querySelectorAll("[data-window]")) {
    button.addEventListener("click", () =>
      act("window_control", { action: button.dataset.window }),
    );
  }
  for (const button of document.querySelectorAll("[data-nav]")) {
    // Back, forward, reload and stop all reach a webview that may be gone: `tab_nav` answers
    // `Ok(())` when there is none, but a webview that exists and refuses (a destroyed
    // controller, a page in the middle of unloading) is a real error and was unhandled here.
    button.addEventListener("click", () => act("tab_nav", { action: button.dataset.nav }));
  }
  const reopen = document.getElementById("reopen");
  if (reopen) {
    reopen.addEventListener("click", () => act("tab_reopen", {}));
  }
  const geckoButton = document.getElementById("gecko-open");
  if (geckoButton) {
    // The view embeds a Windows program; everywhere else there is nothing to open, and a
    // button that can only fail is worse than none.
    const info = await invoke("app_info").catch(() => null);
    geckoButton.hidden = !(info && info.os === "windows");
    geckoButton.addEventListener("click", () => {
      invoke("gecko_open").catch((error) => {
        // What the backend says is the reason it could not start (no runtime, a runtime of
        // the wrong kind, a profile in use); the reader needs the sentence, not a code.
        const reason = (error && (error.message || error.code)) || String(error);
        report("gecko open failed: " + reason);
        showToast(`${t("The Gecko view could not start")}: ${reason}`);
      });
    });
  }
  for (const handle of document.querySelectorAll("[data-resize]")) {
    handle.addEventListener("mousedown", (event) => {
      event.preventDefault();
      act("window_resize", { direction: handle.dataset.resize });
    });
  }

  // The title bar drags the window, and a double click maximizes it.
  //
  // The drag waits for the pointer to actually move. Handing the mouse to the window's
  // move loop on mousedown (start_dragging does ReleaseCapture + WM_NCLBUTTONDOWN with
  // HTCAPTION) means the page never sees the first click finish, so the second click
  // counts as the first one and no double click is emitted - the window would not
  // maximize. A few pixels tell a drag from a click.
  let dragFrom = null;
  const onTitlebar = (event) =>
    !event.target.closest("button") && !event.target.closest(".tab");
  drag.addEventListener("mousedown", (event) => {
    if (event.button !== 0 || !onTitlebar(event)) return;
    dragFrom = { x: event.screenX, y: event.screenY };
  });
  drag.addEventListener("mousemove", (event) => {
    if (!dragFrom) return;
    // The button can go up outside this element, where no mouseup arrives.
    if ((event.buttons & 1) === 0) {
      dragFrom = null;
      return;
    }
    if (Math.abs(event.screenX - dragFrom.x) + Math.abs(event.screenY - dragFrom.y) < 4) return;
    dragFrom = null;
    act("window_drag");
  });
  drag.addEventListener("mouseup", () => {
    dragFrom = null;
  });
  drag.addEventListener("dblclick", (event) => {
    if (!onTitlebar(event)) return;
    act("window_control", { action: "max" });
  });

  window.addEventListener("keydown", (event) => {
    // The in-window fallback for docking, kept because the global shortcut can be
    // refused by the platform. It lives here rather than in the injected script: the
    // strip is a page this app serves, so a site cannot reach this handler.
    if (event.altKey && event.shiftKey && event.key.startsWith("Arrow")) {
      event.preventDefault();
      act("snap", { direction: event.key.replace("Arrow", "").toLowerCase() });
      return;
    }
    // Every other combination is looked up in the one table the backend answers by: the
    // strip says which keys were pressed and the backend says what they mean, from the
    // settings. The strip used to carry a table of its own, which had never heard of a
    // rebinding - Ctrl+T opened a tab after "New tab" had been moved, a combination the
    // reader had unbound was still swallowed, and tab search and grouping had no key at
    // all while the strip had the keyboard.
    const combo = comboOf(event);
    if (!boundCombos(settings).includes(combo)) return;
    // Escape is left to the page as well, as it is inside a site: it closes what is open
    // and still reaches the address bar, which puts the address back.
    if (combo !== "escape") event.preventDefault();
    act("shortcut", { combo });
  }, true);

  var suggestOpen = false;
  var suggestItems = [];
  var suggestIndex = -1;
  var suggestQuery = "";
  var takeSuggestions = (query) => (items) => {
    suggestItems = Array.isArray(items) ? items : [];
    suggestIndex = -1;
    suggestQuery = query;
  };
  var restoreQuery = () => {
    if (suggestIndex < 0) return;
    suggestIndex = -1;
    urlInput.value = suggestQuery;
    urlInput.setSelectionRange(urlInput.value.length, urlInput.value.length);
  };
  var moveSuggestion = (step) => {
    if (!suggestItems.length) return;
    let next = suggestIndex + step;
    if (next < 0) next = suggestItems.length - 1;
    if (next >= suggestItems.length) next = 0;
    suggestIndex = next;
    const item = suggestItems[next];
    urlInput.value = item.url;
    urlInput.setSelectionRange(item.url.length, item.url.length);
    invoke("suggest_active", { index: next }).catch(() => {});
  };
  var resetSuggestion = () => {
    suggestIndex = -1;
    invoke("suggest_active", { index: -1 }).catch(() => {});
  };
  var feedSuggest = (text) => {
    if (!suggestOpen) {
      suggestOpen = true;
      const box = urlInput.getBoundingClientRect();
      invoke("suggest_open", { x: box.left, width: box.width })
        .then(() => invoke("suggest_feed", { text }))
        .then(takeSuggestions(text))
        .catch((error) => {
          suggestOpen = false;
          report(`suggest open failed: ${error}`);
        });
      return;
    }
    invoke("suggest_feed", { text }).then(takeSuggestions(text)).catch(() => {});
  };
  const closeSuggest = () => {
    if (!suggestOpen) return;
    suggestOpen = false;
    suggestItems = [];
    resetSuggestion();
    invoke("overlay_close").catch(() => {});
  };

  urlInput.addEventListener("keydown", (event) => {
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      moveSuggestion(event.key === "ArrowDown" ? 1 : -1);
      return;
    }
    if (event.key.length === 1 || event.key === "Backspace" || event.key === "Delete") {
      // Only the query is put back here. `input` follows this event and is what feeds the
      // suggestions, so asking here as well sent every keystroke twice - once with the text
      // from before the key and once with the text after it.
      restoreQuery();
    }
  });
  urlInput.addEventListener("input", () => feedSuggest(urlInput.value));

  // The address bar having the keyboard is what "show the bookmarks bar while the address
  // bar is in use" means. Driven from the field's own focus and blur rather than from the
  // six places that call `.focus()`: the element already knows, and every one of those
  // callers would otherwise have to remember to tell the bar as well.
  urlInput.addEventListener("focus", () => {
    urlEditActive = true;
    if ((settings.bookmark_bar_mode || "") === "address") renderBookmarks(lastBookmarks);
  });
  urlInput.addEventListener("blur", () => {
    urlEditActive = false;
    if ((settings.bookmark_bar_mode || "") === "address") renderBookmarks(lastBookmarks);
  });

  const urlInsert = (text) => {
    restoreQuery();
    const start = urlInput.selectionStart ?? urlInput.value.length;
    const end = urlInput.selectionEnd ?? start;
    if (text === "\b") {
      if (start !== end) urlInput.setRangeText("", start, end, "end");
      else if (start > 0) urlInput.setRangeText("", start - 1, start, "end");
    } else {
      urlInput.setRangeText(text, start, end, "end");
    }
    urlInput.dispatchEvent(new Event("input"));
  };

  const urlKey = (key) => {
    urlInput.focus();
    const start = urlInput.selectionStart ?? 0;
    const end = urlInput.selectionEnd ?? start;
    const move = (at) => urlInput.setSelectionRange(at, at);
    if (key === "down" || key === "up") {
      moveSuggestion(key === "down" ? 1 : -1);
      return;
    }
    if (key === "left") move(end > start ? start : Math.max(0, start - 1));
    else if (key === "right") move(end > start ? end : Math.min(urlInput.value.length, end + 1));
    else if (key === "home") move(0);
    else if (key === "end") move(urlInput.value.length);
    else if (key === "delete") {
      if (start !== end) urlInput.setRangeText("", start, end, "end");
      else if (end < urlInput.value.length) urlInput.setRangeText("", end, end + 1, "end");
      urlInput.dispatchEvent(new Event("input"));
    } else if (key === "select-all") {
      urlInput.select();
    } else if (key === "delete-word") {
      const boundary = /[\s/.:?&=#@_-]/;
      let at = start;
      while (at > 0 && !boundary.test(urlInput.value[at - 1])) at -= 1;
      while (at > 0 && boundary.test(urlInput.value[at - 1])) at -= 1;
      if (at === start && start > 0) at = start - 1;
      urlInput.setRangeText("", at, Math.max(end, start), "end");
      urlInput.dispatchEvent(new Event("input"));
    } else if (key === "copy" || key === "cut") {
      const selected = urlInput.value.slice(start, end);
      if (selected) {
        if (key === "cut") {
          // Only drop the selected text once the copy went through; a refused write
          // used to clear the field and leave nothing on the clipboard.
          invoke("clipboard_write", { text: selected })
            .then(() => {
              urlInput.setRangeText("", start, end, "end");
              urlInput.dispatchEvent(new Event("input"));
            })
            .catch(fail);
        } else {
          invoke("clipboard_write", { text: selected }).catch(fail);
        }
      }
    } else if (key === "paste") {
      invoke("clipboard_read")
        .then((text) => {
          if (text) urlInsert(String(text).replace(/[\r\n]+/g, " "));
        })
        .catch(fail);
    }
  };

  window.__mixUrlInsert = urlInsert;
  window.__mixUrlKey = urlKey;
  await listen("ui:url-insert", (event) => urlInsert(event.payload || ""));
  await listen("ui:url-key", (event) => urlKey(event.payload || ""));
  urlInput.addEventListener("blur", () => closeSuggest());

  let badUrlTimer = null;
  const flagBadUrl = () => {
    urlInput.classList.add("invalid");
    urlInput.title = t("Not a web address");
    if (badUrlTimer) clearTimeout(badUrlTimer);
    badUrlTimer = setTimeout(() => {
      urlInput.classList.remove("invalid");
      urlInput.title = "";
    }, 1600);
  };

  // One answer for every way the bar's text is committed - Enter in the field and the key a
  // page forwards - so "Search results open in" cannot be honoured on one and ignored on
  // the other. The decision itself lives in `address.js`, which the overlay asks too when a
  // suggestion is clicked.
  const commitAddress = (text) => {
    let plan = commitPlan(text, settings);
    // The app's own pages are served to this browser's webviews and mean nothing to the
    // runtime behind the Gecko view, so one typed there opens a tab of this browser instead.
    if (isGecko(selected) && plan.command === "tab_navigate" && isAppUrl(plan.args.url)) {
      plan = { command: "tab_new", args: { url: plan.args.url } };
    }
    invoke(plan.command, plan.args).catch(flagBadUrl);
  };

  urlInput.addEventListener("keydown", (event) => {
    // A press that confirms an input method's candidate window is not a commit: Enter there
    // belongs to the composition, and committing the half-typed letters opened a search for
    // them instead of waiting for the word.
    if (event.isComposing) return;
    if (event.key === "Enter") {
      commitAddress(urlInput.value);
      closeSuggest();
      urlInput.blur();
    }
    if (event.key === "Escape") {
      closeSuggest();
      syncUrl();
      urlInput.blur();
    }
  });


  downloadPill.addEventListener("click", () => {
    const box = downloadPill.getBoundingClientRect();
    act("overlay_open_at", {
      kind: "downloads",
      x: Math.round(Math.min(box.left, window.innerWidth - 370)),
      y: Math.round(box.bottom + 4),
    });
  });

  document.getElementById("theme-btn").addEventListener("click", () => act("overlay_toggle", { kind: "app_menu" }));

  // A press anywhere in the strip dismisses an open overlay. The page half of this lives in
  // the injected script and the sidebar has its own; the overlay is a webview of its own, so
  // clicks in the toolbar, the tab strip and the address bar never reach it.
  //
  // Every control counts, not just empty space: a press on a toolbar button while a panel is
  // open used to be ignored, and the panel went away only if it happened to hold the keyboard
  // focus - a race with a webview that was created a moment earlier, which is why it worked
  // sometimes. The one exception is the button that toggles this very menu, whose own click
  // already decides whether to close or open.
  document.addEventListener(
    "pointerdown",
    (event) => {
      if (!window.__mixOverlay) return;
      const target = event.target;
      if (target && target.closest && target.closest("#theme-btn")) return;
      window.__mixOverlay = false;
      invoke("overlay_close").catch(() => {});
    },
    true,
  );
  document.getElementById("tab-new").addEventListener("click", () => {
    report("ui new tab clicked page=" + PAGE + " own=" + (window.__mixWindow || windowTag()));
    act("tab_new", {});
  });

  document.addEventListener(
    "click",
    (event) => {
      const button = event.target.closest("[data-action='screenshot']");
      if (!button || !event.ctrlKey) return;
      event.preventDefault();
      event.stopPropagation();
      act("tab_screenshot", { full: true });
    },
    true,
  );

}

boot().catch((error) => reportError("boot", error));
