// Runs the three download lists for real - the bubble in the overlay, the downloads page
// and the sidebar - and checks the thing a reader notices: a button stays where a click
// started.
//
// A download reports progress several times a second, and all three rebuilt their rows on
// every report. The element under the pointer was replaced between the two halves of a
// click, so the click never happened: Pause, Cancel and Open were dead while anything was
// running. A rebuild is easy to write and impossible to see in a page that draws once,
// which is why the pages are imported and repainted here rather than read.
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const problems = [];
const expect = (what, got, want) => {
  if (JSON.stringify(got) !== JSON.stringify(want)) {
    problems.push(`${what}: expected ${JSON.stringify(want)}, got ${JSON.stringify(got)}`);
  }
};
process.on("unhandledRejection", (error) => {
  problems.push("unhandled rejection: " + String(error && error.stack ? error.stack : error).split("\n").slice(0, 3).join(" | "));
});

class El {
  constructor(tag) {
    this.tagName = String(tag).toUpperCase();
    this.children = [];
    this.parent = null;
    this.listeners = {};
    this.style = new Proxy(
      { setProperty() {} },
      { get: (t, k) => (k in t ? t[k] : ""), set: (t, k, v) => { t[k] = v; return true; } },
    );
    this.dataset = {};
    this.className = "";
    this.textContent = "";
    this.value = "";
    this.title = "";
    this.hidden = false;
    this.classList = {
      add: (...c) => { for (const x of c) if (!this.className.split(" ").includes(x)) this.className += " " + x; },
      remove: (...c) => { this.className = this.className.split(" ").filter((y) => !c.includes(y)).join(" "); },
      toggle: (c, on) => { const want = on === undefined ? !this.classList.contains(c) : on; if (want) this.classList.add(c); else this.classList.remove(c); },
      contains: (c) => this.className.split(" ").includes(c),
    };
  }
  append(...nodes) {
    for (const node of nodes) {
      if (node === null || node === undefined) continue;
      if (node.parent) node.parent.children = node.parent.children.filter((c) => c !== node);
      node.parent = this;
      this.children.push(node);
    }
  }
  appendChild(node) { this.append(node); return node; }
  insertBefore(node, ref) {
    if (node.parent) node.parent.children = node.parent.children.filter((c) => c !== node);
    node.parent = this;
    const at = this.children.indexOf(ref);
    if (at < 0) this.children.push(node);
    else this.children.splice(at, 0, node);
    return node;
  }
  replaceChildren(...nodes) {
    for (const child of this.children) child.parent = null;
    this.children = nodes.filter(Boolean);
    for (const child of this.children) child.parent = this;
  }
  removeChild(node) {
    this.children = this.children.filter((c) => c !== node);
    if (node.parent === this) node.parent = null;
    return node;
  }
  remove() {
    if (!this.parent) return;
    this.parent.children = this.parent.children.filter((c) => c !== this);
    this.parent = null;
  }
  addEventListener(type, handler) { (this.listeners[type] ||= []).push(handler); }
  removeEventListener() {}
  click() {
    const event = { target: this, preventDefault() {}, stopPropagation() {} };
    for (const handler of (this.listeners.click || []).slice()) handler(event);
  }
  querySelectorAll(selector) {
    const wanted = selector.split(",").map((part) => part.trim().replace(/^\./, ""));
    const hits = this.children.filter((child) => wanted.some((name) => child.classList.contains(name)));
    // Descendants too, as the real one does: a bubble row holds its text in a block.
    for (const child of this.children) hits.push(...child.querySelectorAll(selector));
    return hits;
  }
  querySelector(selector) { return this.querySelectorAll(selector)[0] || null; }
  closest(selector) {
    for (let node = this; node; node = node.parent) {
      if (node.classList && node.classList.contains(selector.replace(/^\./, ""))) return node;
    }
    return null;
  }
  contains(node) {
    for (let at = node; at; at = at.parent) if (at === this) return true;
    return false;
  }
  focus() {}
  blur() {}
  select() {}
  setSelectionRange() {}
  scrollTo() {}
  scrollIntoView() {}
  setPointerCapture() {}
  getBoundingClientRect() { return { x: 0, y: 0, left: 0, top: 0, right: 0, bottom: 0, width: 0, height: 0 }; }
  get firstChild() { return this.children[0] || null; }
  get childElementCount() { return this.children.length; }
}

let roots = {};
let calls = [];
let listeners = {};
let timers = [];
let downloads = [];
let bookmarks = [];
let settings = {};

const invoke = async (command, args) => {
  calls.push([command, args]);
  if (command === "settings_get") return { ...settings };
  if (command === "theme_get") return { colors: {}, radius: 15, tab_radius: 8, font_size: 13, font_family: "" };
  if (command === "app_info") return { version: "0.0.0", git: "check" };
  // A fresh answer every time, as an IPC call gives: nothing here may depend on the list
  // object being the same one the page saw before.
  if (command === "download_list") return downloads.map((task) => ({ ...task }));
  if (command === "bookmark_list") return bookmarks.map((mark) => ({ ...mark }));
  if (command.endsWith("_list")) return [];
  return null;
};
const listen = async (name, handler) => {
  (listeners[name] ||= []).push(handler);
  return () => {};
};

/** A page, from a clean slate: its own elements, calls, events and timers. */
function reset({ hash = "", ...extra } = {}) {
  roots = {};
  calls = [];
  listeners = {};
  timers = [];
  downloads = [];
  bookmarks = [];
  settings = {
    language: "en",
    sidebar: "left",
    sidebar_views: ["bookmarks", "downloads", "history", "tabs"],
    ...extra,
  };
  globalThis.document = {
    createElement: (tag) => new El(tag),
    getElementById: (id) => (roots[id] = roots[id] || new El("div")),
    querySelectorAll: () => [],
    querySelector: () => null,
    addEventListener() {},
    body: new El("body"),
    documentElement: new El("html"),
    title: "",
  };
  globalThis.location = { hash, protocol: "http:", host: "tauri.localhost", origin: "http://tauri.localhost", reload() {} };
  globalThis.matchMedia = () => ({ matches: false, addEventListener() {} });
  globalThis.getComputedStyle = () => ({ paddingTop: "0px", paddingBottom: "0px", height: "0px", maxHeight: "none", opacity: "1" });
  globalThis.ResizeObserver = class {
    observe() {}
    disconnect() {}
  };
  globalThis.requestAnimationFrame = (run) => { run(0); return 1; };
  globalThis.cancelAnimationFrame = () => {};
  globalThis.window = globalThis;
  globalThis.innerWidth = 628;
  globalThis.innerHeight = 684;
  globalThis.addEventListener = () => {};
  globalThis.removeEventListener = () => {};
  // The downloads page polls once a second; the poll is run by hand here, and a timer left
  // pending would keep the gate alive for nothing.
  globalThis.setInterval = (run) => { timers.push(run); return timers.length; };
  globalThis.clearInterval = () => {};
  globalThis.__TAURI__ = { core: { invoke }, event: { listen } };
}

const settle = () => new Promise((resolve) => setTimeout(resolve, 30));
const fire = (name, payload) => {
  for (const handler of (listeners[name] || []).slice()) handler({ payload });
};
const load = async (file, tag) => {
  await import(pathToFileURL(join(root, file)).href + "?run=" + tag);
  await settle();
};
const find = (node, className) => {
  if (node.classList.contains(className)) return node;
  for (const child of node.children) {
    const hit = find(child, className);
    if (hit) return hit;
  }
  return null;
};
const rowsOf = (list, className) => list.children.filter((el) => el.classList.contains(className));
/** What a node holds, as one line: for a failure that says a panel is empty. */
const outline = (node) =>
  `${node.tagName.toLowerCase()}.${node.className}` +
  (node.children.length ? "(" + node.children.map(outline).join(" ") + ")" : "");
const labels = (rows) => rows.map((row) => row.querySelector(".download-name, .title, .label")?.textContent);
const button = (row, text) =>
  row.children.find((el) => el.tagName === "BUTTON" && el.textContent === text) || null;
const called = (command, args) => calls.some(([name, given]) => name === command && JSON.stringify(given) === JSON.stringify(args));

const task = (id, state, extra = {}) => ({
  id,
  url: `https://example.test/${id}.zip`,
  path: `C:/downloads/${id}.zip`,
  file_name: `${id}.zip`,
  state,
  bytes: 0,
  total: 0,
  speed: 0,
  paused: false,
  queued: false,
  error: "",
  ...extra,
});
const running = (id, bytes) => task(id, "started", { bytes, total: 10000, speed: 500 });
const finished = (id) => task(id, "finished", { bytes: 900, total: 900 });

/** The bubble: repainted by `download:changed`, which a running download sends often. */
async function bubble() {
  reset({ hash: "#downloads" });
  downloads = [running(1, 2000), finished(2)];
  await load("src/overlay.js", "bubble");
  const list = find(roots.menu, "download-list");
  if (!list) {
    return problems.push(
      "the bubble drew no list: " + outline(roots.menu) + " calls=" + JSON.stringify(calls) + " hash=" + globalThis.location.hash,
    );
  }
  let rows = rowsOf(list, "download-row");
  expect("the bubble lists the newest download first", labels(rows), ["2.zip", "1.zip"]);
  const [row2, row1] = rows;
  const pause = button(row1, "Pause");
  if (!pause) return problems.push("a running download in the bubble has no Pause button");

  downloads = [running(1, 6000), finished(2)];
  fire("download:changed", downloads.map((item) => ({ ...item })));
  await settle();
  rows = rowsOf(list, "download-row");
  expect("a progress report keeps the bubble's rows", [rows[0] === row2, rows[1] === row1], [true, true]);
  expect("and the button a press started on", button(row1, "Pause") === pause, true);
  expect("while the progress is shown", row1.querySelector(".download-meta").textContent.includes("60%"), true);
  pause.click();
  await settle();
  expect("pressing it after the report pauses the download", called("download_pause", { id: 1, paused: true }), true);

  // Paused: the same button says Resume and asks for the opposite.
  downloads = [task(1, "paused", { bytes: 6000, total: 10000, paused: true }), finished(2)];
  fire("download:changed", downloads.map((item) => ({ ...item })));
  await settle();
  expect("the same button now offers Resume", button(row1, "Resume") === pause, true);
  pause.click();
  await settle();
  expect("and resumes", called("download_pause", { id: 1, paused: false }), true);

  // A new download goes to the front; the rows that were there are the same elements.
  downloads = [task(1, "paused", { bytes: 6000, total: 10000, paused: true }), finished(2), running(3, 100)];
  fire("download:changed", downloads.map((item) => ({ ...item })));
  await settle();
  rows = rowsOf(list, "download-row");
  expect("a new download takes the front", labels(rows), ["3.zip", "2.zip", "1.zip"]);
  expect("without replacing the rows already there", [rows[1] === row2, rows[2] === row1], [true, true]);

  // Finished: the row stays, and offers Open instead.
  downloads = [finished(1), finished(2), running(3, 100)];
  fire("download:changed", downloads.map((item) => ({ ...item })));
  await settle();
  expect("a finished row keeps its element", rowsOf(list, "download-row")[2] === row1, true);
  const open = button(row1, "Open");
  if (!open) return problems.push("a finished download in the bubble has no Open button");
  open.click();
  await settle();
  expect("and Open opens it", called("download_open", { id: 1 }), true);

  downloads = [];
  fire("download:changed", []);
  await settle();
  expect("an empty list says so", rowsOf(list, "download-empty").length, 1);
  expect("and holds no rows", rowsOf(list, "download-row").length, 0);
}

/** The downloads page: repainted by a poll that sees a running download change every time. */
async function page() {
  reset();
  downloads = [running(1, 2000), finished(2)];
  await load("src/pages/downloads.js", "page");
  const list = roots.main.children[roots.main.children.length - 1];
  let rows = rowsOf(list, "entry");
  expect("the page lists the newest download first", labels(rows), ["2.zip", "1.zip"]);
  const [row2, row1] = rows;
  const pause = button(row1, "Pause");
  if (!pause) return problems.push("a running download on the page has no Pause button");

  downloads = [running(1, 6000), finished(2)];
  for (const run of timers) await run();
  await settle();
  rows = rowsOf(list, "entry");
  expect("a poll keeps the page's rows", [rows[0] === row2, rows[1] === row1], [true, true]);
  expect("and the button a press started on", button(row1, "Pause") === pause, true);
  pause.click();
  await settle();
  expect("pressing it after the poll pauses the download", called("download_pause", { id: 1, paused: true }), true);

  downloads = [task(1, "failed", { bytes: 6000, total: 10000, error: "needs sign in" }), finished(2)];
  for (const run of timers) await run();
  await settle();
  expect("a failed row keeps its element", rowsOf(list, "entry")[1] === row1, true);
  expect("and offers Try again", Boolean(button(row1, "Try again")), true);
  expect("with the reason the backend gave", row1.querySelector(".host").textContent.includes("needs sign in"), true);

  downloads = [];
  for (const run of timers) await run();
  await settle();
  expect("an empty page says so", rowsOf(list, "empty").length, 1);
}

/** The sidebar: a progress report must not rebuild whichever panel is open. */
async function sidebar() {
  reset({ sidebar_views: ["downloads"] });
  downloads = [running(1, 2000), finished(2)];
  await load("src/pages/sidebar.js", "sidebar");
  let rows = rowsOf(roots.body, "row");
  expect("the sidebar lists the downloads", labels(rows), ["1.zip", "2.zip"]);
  if (!rows.length) return problems.push("the sidebar drew nothing: " + outline(roots.body) + " calls=" + JSON.stringify(calls));
  const first = rows[0];

  downloads = [running(1, 6000), finished(2)];
  fire("download:changed", downloads.map((item) => ({ ...item })));
  await settle();
  rows = rowsOf(roots.body, "row");
  expect("a progress report keeps the sidebar's rows", rows[0] === first, true);
  first.click();
  await settle();
  expect("and the row still opens its download", called("download_open", { id: 1 }), true);

  // Another panel is showing now: the views no longer include downloads, so the buttons
  // switch to the first one that is left.
  bookmarks = [{ title: "One", url: "https://one.test/" }, { title: "Two", url: "https://two.test/" }];
  globalThis.__mixSidebarViews(["bookmarks"]);
  await settle();
  const marks = rowsOf(roots.body, "row");
  expect("the bookmarks panel shows its rows", labels(marks), ["One", "Two"]);
  const asked = calls.filter(([command]) => command === "download_list").length;
  downloads = [running(1, 9000), finished(2)];
  fire("download:changed", downloads.map((item) => ({ ...item })));
  await settle();
  expect("a progress report does not reach it", calls.filter(([command]) => command === "download_list").length, asked);
  expect("and leaves its rows alone", rowsOf(roots.body, "row").map((el, at) => el === marks[at]), [true, true]);

  // Back to the downloads: the rows made before are put back, not made again.
  globalThis.__mixSidebarViews(["downloads"]);
  await settle();
  expect("the download rows come back as they were", rowsOf(roots.body, "row")[0] === first, true);
}

/** The helper itself: nothing moves when nothing changed. */
async function helper() {
  const { reconcile } = await import(pathToFileURL(join(root, "src/reconcile.js")).href);
  const box = new El("div");
  let moves = 0;
  let made = 0;
  for (const name of ["append", "insertBefore"]) {
    const original = box[name];
    box[name] = function (...args) { moves += 1; return original.apply(this, args); };
  }
  const rows = new Map();
  const create = () => { made += 1; return { el: new El("div") }; };
  const update = (record, item) => { record.el.textContent = item.name; };
  const key = (item) => item.id;

  reconcile(box, rows, [{ id: "a", name: "A" }, { id: "b", name: "B" }], key, create, update);
  expect("two rows, in order", box.children.map((el) => el.textContent), ["A", "B"]);
  const [a, b] = box.children;
  moves = 0;
  made = 0;
  reconcile(box, rows, [{ id: "a", name: "A2" }, { id: "b", name: "B" }], key, create, update);
  expect("an unchanged list moves nothing", moves, 0);
  expect("and makes nothing", made, 0);
  expect("while the text is brought up to date", [box.children[0] === a, a.textContent], [true, "A2"]);

  reconcile(box, rows, [{ id: "b", name: "B" }, { id: "a", name: "A2" }], key, create, update);
  expect("a reorder moves one row", moves, 1);
  expect("into the new order", box.children.map((el) => el === b), [true, false]);

  moves = 0;
  reconcile(box, rows, [{ id: "b", name: "B" }, { id: "c", name: "C" }, { id: "a", name: "A2" }], key, create, update);
  expect("a new row is made once", made, 1);
  expect("and nothing else moves", moves, 1);
  expect("the rows already there are kept", [box.children[0] === b, box.children[2] === a], [true, true]);

  reconcile(box, rows, [], key, create, update);
  expect("rows that are gone are taken out", box.children.length, 0);
  expect("and forgotten", rows.size, 0);
}

for (const run of [helper, bubble, page, sidebar]) {
  try {
    await run();
  } catch (error) {
    problems.push(`${run.name} threw: ${String(error && error.stack ? error.stack : error).split("\n").slice(0, 3).join(" | ")}`);
  }
}

if (problems.length) {
  for (const problem of problems) console.error("FAIL " + problem);
  process.exit(1);
}
console.log("ok   downloads: rows and their buttons survive progress reports in the bubble, the page and the sidebar");
