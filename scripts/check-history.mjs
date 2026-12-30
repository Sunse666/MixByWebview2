// Runs the history page for real and presses the two controls that used to misbehave.
//
// Typing in the search redrew up to five hundred rows for every letter, so the list lagged
// behind the field and each redraw threw away the row a click had started on. And the
// "Clear browsing data" button stayed live while the clear ran, so a second press started a
// second clear over the first and whichever answered last decided what the page showed.
// Neither is visible in a page that is only checked for booting.
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { El } from "./stub-el.mjs";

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

const VISITS = [
  { url: "https://example.com/one", title: "Example one", at: 3000, visits: 2 },
  { url: "https://example.com/two", title: "Example two", at: 2000, visits: 1 },
  { url: "https://other.test/page", title: "Other", at: 1000, visits: 1 },
];

let roots = {};
let calls = [];
let timers = [];
let visits = [];
let clearAnswer = async () => null;

const invoke = async (command, args) => {
  calls.push([command, args]);
  if (command === "settings_get") return { language: "en" };
  if (command === "theme_get") return { colors: {}, radius: 15, tab_radius: 8, font_size: 13, font_family: "" };
  if (command === "history_list") {
    const offset = (args && args.offset) || 0;
    const limit = args && typeof args.limit === "number" ? args.limit : visits.length;
    return visits.slice(offset, offset + limit).map((visit) => ({ ...visit }));
  }
  if (command === "history_count") return visits.length;
  if (command === "history_clear") return clearAnswer();
  return null;
};
const listen = async () => () => {};

function reset() {
  roots = {};
  calls = [];
  timers = [];
  visits = VISITS.map((visit) => ({ ...visit }));
  clearAnswer = async () => null;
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
  globalThis.location = { hash: "", protocol: "http:", host: "tauri.localhost", origin: "http://tauri.localhost", reload() {} };
  globalThis.matchMedia = () => ({ matches: false, addEventListener() {} });
  globalThis.getComputedStyle = () => ({ paddingTop: "0px", paddingBottom: "0px", height: "0px", maxHeight: "none", opacity: "1" });
  globalThis.ResizeObserver = class {
    observe() {}
    disconnect() {}
  };
  globalThis.requestAnimationFrame = (run) => { run(0); return 1; };
  globalThis.cancelAnimationFrame = () => {};
  globalThis.window = globalThis;
  globalThis.addEventListener = () => {};
  globalThis.removeEventListener = () => {};
  // The page polls every second and a half; the poll is run by hand here, and a timer left
  // pending would keep the gate alive for nothing.
  globalThis.setInterval = (run) => { timers.push(run); return timers.length; };
  globalThis.clearInterval = () => {};
  globalThis.__TAURI__ = { core: { invoke }, event: { listen } };
}

const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
/// The visit rows, wherever the page has put them: the list groups them by day.
const entries = (node) => {
  const found = [];
  for (const child of node.children) {
    if (child.classList.contains("entry")) found.push(child);
    else found.push(...entries(child));
  }
  return found;
};
const titles = (list) => entries(list).map((row) => row.querySelector(".title").textContent);

async function run() {
  reset();
  await import(pathToFileURL(join(root, "src/pages/history.js")).href + "?run=history");
  await wait(30);

  // head, the search bar, the site chips, the datalist, the selection bar, the list, "Load more"
  const main = roots.main;
  const [search, clearAll] = main.children[1].children;
  const [selectAll, removeSelected] = main.children[4].children;
  const list = main.children[5];
  expect("every visit is listed", titles(list), ["Example one", "Example two", "Other"]);

  let repaints = 0;
  const replace = list.replaceChildren.bind(list);
  list.replaceChildren = (...nodes) => { repaints += 1; return replace(...nodes); };
  const first = entries(list)[0];

  // Three letters, one after the other, as typing sends them.
  repaints = 0;
  for (const typed of ["exa", "exam", "examp"]) {
    search.value = typed;
    search.dispatch("input");
  }
  await wait(60);
  expect("typing does not redraw the list for every letter", repaints, 0);
  expect("and the rows stay where they were", entries(list)[0] === first, true);
  await wait(220);
  expect("the list is drawn once the typing pauses", repaints, 1);
  expect("with the visits that match", titles(list), ["Example one", "Example two"]);

  // "Select all" has to agree with the rows on screen, whatever the field says.
  selectAll.click();
  await wait(30);
  expect("Select all counts the rows that are shown", removeSelected.textContent, "Delete selected (2)");

  // A clear that takes a moment: the button is not live until it has answered.
  let release;
  clearAnswer = () => new Promise((resolve) => { release = resolve; });
  const clears = () => calls.filter(([command]) => command === "history_clear").length;
  clearAll.click();
  await wait(30);
  expect("the button is disabled while the clear runs", clearAll.disabled, true);
  clearAll.click();
  await wait(30);
  expect("and a second press starts nothing", clears(), 1);
  release();
  await wait(30);
  expect("the button comes back", clearAll.disabled, false);
  expect("and the list is empty", titles(list), []);

  // A refused clear: the rows stay, the reason is on screen, and the button works again.
  for (const poll of timers) await poll();
  await wait(30);
  expect("the rows come back with the next poll", titles(list), ["Example one", "Example two"]);
  clearAnswer = () => Promise.reject(new Error("the file is locked"));
  clearAll.click();
  await wait(30);
  expect("a refused clear leaves the button usable", clearAll.disabled, false);
  expect("and the rows on screen", titles(list), ["Example one", "Example two"]);
  expect("and says why", document.body.children[document.body.children.length - 1].textContent, "the file is locked");
}

try {
  await run();
} catch (error) {
  problems.push("history threw: " + String(error && error.stack ? error.stack : error).split("\n").slice(0, 3).join(" | "));
}

if (problems.length) {
  for (const problem of problems) console.error("FAIL " + problem);
  process.exit(1);
}
// The toast from the refused clear is still on its way out; the gate carries on with the
// next page while it does.
console.log("ok   history: the search waits for a pause, and the clear button is not live while it runs");
