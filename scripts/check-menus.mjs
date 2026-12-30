// Runs the overlay's own menus for real: the app menu's extensions column and the page
// context menu.
//
// Both fail in ways a reader sees and a text check cannot. A tick that does not follow the
// press that made it looks like a switch that does not work. And a row that opens whatever
// address the page put under the pointer let a `file:` link put a file from the reader's
// disk in a tab. The overlay is imported the way the browser imports it - its hash decides
// which menu boots - and driven with the events a pointer sends.
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { El, outline, rowsOf } from "./stub-el.mjs";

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

const EXTENSIONS = [
  { key: "alpha", name: "Alpha", version: "1.0", status: "loaded", icon: null, description: "the first one" },
  { key: "beta", name: "Beta", version: "2.0", status: "loaded", icon: null, description: "the second one" },
];

let roots = {};
let calls = [];
let listeners = {};
let context = {};

const invoke = async (command, args) => {
  calls.push([command, args]);
  if (command === "settings_get") return { language: "en", hidden_extensions: [] };
  if (command === "ext_list") return EXTENSIONS.map((ext) => ({ ...ext }));
  if (command === "menu_context_get") return { ...context };
  if (command === "theme_get") return { colors: {}, radius: 15, tab_radius: 8, font_size: 13, font_family: "" };
  if (command === "app_info") return { version: "0.0.0", git: "check" };
  if (command === "translate_state" || command === "translate_site_state") return false;
  if (command === "settings_set") return { hidden_extensions: args.patch.hidden_extensions };
  if (command.endsWith("_list")) return [];
  if (command === "favicon_map") return {};
  return null;
};
const listen = async (name, handler) => {
  (listeners[name] ||= []).push(handler);
  return () => {};
};

/** A menu, from a clean slate: its own elements, calls and events. */
function reset(hash) {
  roots = {};
  calls = [];
  listeners = {};
  context = {};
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
  // The backend hands the overlay this while a resize is in flight; a column opening asks
  // for it, and a stub without it would fail the press rather than the code under test.
  globalThis.__mixSizing = () => {};
  globalThis.__TAURI__ = { core: { invoke }, event: { listen } };
}

const settle = () => new Promise((resolve) => setTimeout(resolve, 30));
const load = async (tag) => {
  await import(pathToFileURL(join(root, "src/overlay.js")).href + "?run=" + tag);
  await settle();
};
const called = (command, args) =>
  calls.some(([name, given]) => name === command && JSON.stringify(given) === JSON.stringify(args));
const labelOf = (row) => {
  const label = row.querySelector(".label");
  return label ? label.textContent : "";
};
const hintOf = (row) => {
  const hint = row.querySelector(".hint");
  return hint ? hint.textContent : null;
};

/** The app menu's extensions column: the tick has to follow the press that made it. */
async function extensionsColumn() {
  reset("#app_menu");
  await load("app");
  const host = rowsOf(roots["app-menu"], "row").find((row) => labelOf(row) === "Extensions");
  if (!host) return problems.push("the app menu has no Extensions row: " + outline(roots["app-menu"]));
  host.dispatch("pointerenter");
  await settle();

  const panel = document.body.children.find((el) => el.classList.contains("submenu"));
  const list = panel && panel.querySelector(".sub-list");
  if (!list) return problems.push("the Extensions row opened no column");
  const entries = rowsOf(list, "row");
  expect("the loaded extensions are listed", entries.map(labelOf), ["Alpha 1.0", "Beta 2.0"]);
  const alpha = entries[0];
  expect("a shown extension is ticked", hintOf(alpha), "\u2713");
  const asked = calls.filter(([command]) => command === "ext_list" || command === "settings_get").length;

  alpha.click();
  await settle();
  expect("the tick follows the press", hintOf(alpha), "");
  expect("and the write names the extension", called("settings_set", { patch: { hidden_extensions: ["alpha"] } }), true);
  expect("the row is still the one that was pressed", rowsOf(list, "row").includes(alpha), true);
  expect("and the column was not built again", calls.filter(([command]) => command === "ext_list" || command === "settings_get").length, asked);
  expect("the other row is untouched", hintOf(entries[1]), "\u2713");

  alpha.click();
  await settle();
  expect("a second press brings it back", hintOf(alpha), "\u2713");
  expect("and writes the empty list", called("settings_set", { patch: { hidden_extensions: [] } }), true);
}

/** The page context menu, for one thing under the pointer. */
async function pageMenu(tag, given) {
  reset("#context_menu");
  context = { selection: "", editable: false, scripts: [], ...given };
  await load("menu-" + tag);
  return rowsOf(roots.menu, "row");
}

async function contextMenu() {
  let rows = await pageMenu("file", { link: "file:///C:/Users/me/tax.pdf" });
  let labels = rows.map(labelOf);
  expect("a link to the reader's disk is not offered as a tab", labels.includes("Open link in new tab"), false);
  expect("but its address can still be copied", labels.includes("Copy link address"), true);

  rows = await pageMenu("script", { link: "javascript:alert(1)" });
  expect("a script address is not offered as a tab", rows.map(labelOf).includes("Open link in new tab"), false);

  rows = await pageMenu("web", { link: "https://example.com/a" });
  const open = rows.find((row) => labelOf(row) === "Open link in new tab");
  if (!open) return problems.push("an https link has no row that opens it: " + rows.map(labelOf).join(", "));
  open.click();
  await settle();
  expect("a web link opens in a new tab", called("tab_new", { url: "https://example.com/a" }), true);
  expect("and the menu closes", called("overlay_close", undefined), true);

  rows = await pageMenu("inline", { image: "data:image/png;base64,AAAA" });
  labels = rows.map(labelOf);
  expect("an inline picture is not offered as a tab", labels.includes("Open image in new tab"), false);
  expect("nor sent to a search engine", labels.includes("Search this image on Google"), false);
  expect("but can still be copied", labels.includes("Copy image address"), true);

  rows = await pageMenu("picture", { image: "https://example.com/p.png" });
  labels = rows.map(labelOf);
  expect("a picture on the web is offered as a tab", labels.includes("Open image in new tab"), true);
  expect("and to the image search", labels.includes("Search this image on Google"), true);
}

for (const run of [extensionsColumn, contextMenu]) {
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
console.log("ok   menus: the extensions tick follows the press, and a page's link opens only the web");
