// Runs the toolbar's own answers to a press, taken from src/app.js as they are.
//
// These four fail without a word. A popup whose address the page chose opened whatever it
// named. The translate button started a second translation over the first. Every keystroke
// in the address bar asked for suggestions twice, once with the text from before the key and
// once with the text after it. And Enter, while an input method was still composing,
// committed the half-typed word. None of that shows in a page that is only checked for
// booting, so each handler is lifted out by matching braces and run against stubs that
// record what it did.
import { readFileSync } from "node:fs";
import vm from "node:vm";
import { isOpenableUrl } from "../src/address.js";

const source = readFileSync(new URL("../src/app.js", import.meta.url), "utf8");
const problems = [];
const expect = (what, got, want) => {
  if (JSON.stringify(got) !== JSON.stringify(want)) {
    problems.push(`${what}: expected ${JSON.stringify(want)}, got ${JSON.stringify(got)}`);
  }
};

/** The index just past the `}` that closes the block opened at `open`. */
function blockEnd(open) {
  let braces = 0;
  for (let i = open; i < source.length; i += 1) {
    const ch = source[i];
    const next = source[i + 1];
    if (ch === "/" && next === "/") {
      const end = source.indexOf("\n", i);
      if (end < 0) break;
      i = end;
      continue;
    }
    if (ch === "/" && next === "*") {
      i = source.indexOf("*/", i) + 1;
      continue;
    }
    if (ch === "'" || ch === '"' || ch === "`") {
      for (i += 1; i < source.length; i += 1) {
        if (source[i] === "\\") i += 1;
        else if (source[i] === ch) break;
      }
      continue;
    }
    if (ch === "{") braces += 1;
    else if (ch === "}") {
      braces -= 1;
      if (braces === 0) return i + 1;
    }
  }
  throw new Error("app.js has a block that never closes");
}

/** The source of a top-level function declaration, `async` or not. */
function functionSource(name) {
  const found = new RegExp(`^(?:async )?function ${name}\\(`, "m").exec(source);
  if (!found) throw new Error(`app.js has no top-level function ${name}`);
  let at = source.indexOf("(", found.index);
  for (let depth = 0; at < source.length; at += 1) {
    if (source[at] === "(") depth += 1;
    else if (source[at] === ")") {
      depth -= 1;
      if (depth === 0) break;
    }
  }
  return source.slice(found.index, blockEnd(source.indexOf("{", at)));
}

/** Every `(event) => { ... }` that follows `needle`, as source. */
function handlersAfter(needle) {
  const found = [];
  for (let at = source.indexOf(needle); at >= 0; at = source.indexOf(needle, at + 1)) {
    const start = at + needle.length;
    if (source[start] !== "(") throw new Error(`unexpected text after ${needle}`);
    found.push(source.slice(start, blockEnd(source.indexOf("{", start))));
  }
  return found;
}

const turn = () => new Promise((resolve) => setTimeout(resolve, 10));

/** A popup: the page chooses the address, so only the web and the app's own pages open. */
function popup() {
  const [text] = handlersAfter('listen("ui:open-url", ');
  const acts = [];
  const reported = [];
  const handler = (here) =>
    new Function("isOpenableUrl", "report", "tabById", "selected", "settings", "act", "return (" + text + ");")(
      isOpenableUrl,
      (message) => reported.push(message),
      () => here,
      "t1",
      { tab_reuse_blank: true },
      (command, args) => acts.push([command, args]),
    );
  const open = (url, here = { id: "t1", url: "https://site.test/" }) => {
    acts.length = 0;
    reported.length = 0;
    handler(here)({ payload: url });
    return acts.slice();
  };

  expect("an https popup becomes a tab", open("https://example.com/a"), [["tab_new", { url: "https://example.com/a" }]]);
  expect("an http popup too", open("http://example.com"), [["tab_new", { url: "http://example.com" }]]);
  expect("and one of the app's own pages", open("http://tauri.localhost/pages/settings.html"), [
    ["tab_new", { url: "http://tauri.localhost/pages/settings.html" }],
  ]);
  expect("a popup into a blank new tab uses that tab", open("https://example.com/a", { id: "t1", url: "http://tauri.localhost/pages/newtab.html" }), [
    ["tab_navigate", { url: "https://example.com/a" }],
  ]);
  for (const refused of [
    "file:///C:/Users/me/tax.pdf",
    "javascript:alert(1)",
    "data:text/html,<script>alert(1)</script>",
    "about:blank",
    "blob:https://example.com/abc",
    "view-source:https://example.com",
    "magnet:?xt=urn:btih:abc",
    "",
    null,
  ]) {
    expect(`a popup to ${JSON.stringify(refused)} opens nothing`, open(refused), []);
  }
  expect("and a refused popup is written to the log", reported.length > 0, true);
}

/** The translate button: a second press while the first translation runs means nothing. */
async function translate() {
  const sandbox = {
    selected: "t1",
    translateOn: false,
    currentExtensions: [],
    calls: [],
    // Every run is kept, so a page that started a second one by mistake is still let go and
    // the fixture reports what it did instead of waiting for a promise that never settles.
    started: [],
    invoke: async (command) => {
      sandbox.calls.push(command);
      if (command === "translate_state") return false;
      return null;
    },
    fail: (failure) => sandbox.calls.push("fail:" + failure),
    runTranslate: () => {
      sandbox.calls.push("run");
      return new Promise((resolve) => { sandbox.started.push(resolve); });
    },
    renderToolbar: () => sandbox.calls.push("render"),
    setTimeout,
  };
  vm.createContext(sandbox);
  vm.runInContext(functionSource("toggleTranslate") + "\nglobalThis.toggleTranslate = toggleTranslate;", sandbox);
  const runs = () => sandbox.calls.filter((call) => call === "run").length;
  const asked = () => sandbox.calls.filter((call) => call === "translate_state").length;
  const finish = () => sandbox.started.splice(0).forEach((resolve) => resolve(true));

  const first = sandbox.toggleTranslate();
  await turn();
  expect("the first press starts a translation", runs(), 1);

  const second = sandbox.toggleTranslate();
  await turn();
  expect("a second press while it runs starts nothing", runs(), 1);
  expect("and asks nothing", asked(), 1);

  finish();
  await Promise.all([first, second]);
  expect("the toolbar is drawn when it finishes", sandbox.calls.includes("render"), true);

  const third = sandbox.toggleTranslate();
  await turn();
  expect("once it has finished the button works again", runs(), 2);
  finish();
  await third;
}

/** The audio state table: tabs that are gone are not kept. */
function audio() {
  const prune = vm.runInNewContext(functionSource("pruneAudio") + "\npruneAudio;", {});
  const state = { a: { playing: true }, b: { playing: false }, c: { muted: true } };
  prune(state, new Set(["a", "c"]));
  expect("the state of a tab that is gone is dropped", Object.keys(state), ["a", "c"]);
  prune(state, new Set());
  expect("and an empty window keeps nothing", Object.keys(state), []);
}

/** The address bar's two key handlers. */
function keydowns() {
  const texts = handlersAfter('urlInput.addEventListener("keydown", ');
  expect("the address bar has its two key handlers", texts.length, 2);
  const records = [];
  const urlInput = {
    value: "rust",
    blur: () => records.push("blur"),
    setSelectionRange() {},
  };
  const make = (text) =>
    new Function("urlInput", "moveSuggestion", "restoreQuery", "feedSuggest", "commitAddress", "closeSuggest", "syncUrl", "return (" + text + ");")(
      urlInput,
      (step) => records.push("move:" + step),
      () => records.push("restore"),
      (text) => records.push("feed:" + text),
      (text) => records.push("commit:" + text),
      () => records.push("close"),
      () => records.push("sync"),
    );
  const [typing, committing] = texts.map(make);
  const press = (handler, event) => {
    records.length = 0;
    let prevented = false;
    handler({ key: "x", preventDefault() { prevented = true; }, ...event });
    return { did: records.slice(), prevented };
  };

  // The field's `input` event is what feeds the suggestions; the key handler only puts the
  // typed query back when a suggestion had been picked with the arrow keys.
  expect("a letter puts the typed query back", press(typing, { key: "a" }).did, ["restore"]);
  expect("and asks for nothing itself", press(typing, { key: "a" }).did.includes("feed:rust"), false);
  expect("Backspace too", press(typing, { key: "Backspace" }).did, ["restore"]);
  expect("the arrows move through the suggestions", press(typing, { key: "ArrowDown" }), { did: ["move:1"], prevented: true });
  expect("both ways", press(typing, { key: "ArrowUp" }), { did: ["move:-1"], prevented: true });
  expect("the input event still feeds the suggestions", source.includes('urlInput.addEventListener("input", () => feedSuggest(urlInput.value));'), true);

  expect("Enter commits what was typed", press(committing, { key: "Enter" }).did, ["commit:rust", "close", "blur"]);
  expect("Escape puts the address back", press(committing, { key: "Escape" }).did, ["close", "sync", "blur"]);
  // The press that confirms an input method's candidates is the method's, not the bar's.
  expect("Enter during a composition commits nothing", press(committing, { key: "Enter", isComposing: true }).did, []);
  expect("Escape during a composition closes nothing", press(committing, { key: "Escape", isComposing: true }).did, []);
}

/** A tab event: only a change of the tab on screen, or of its address, redraws the toolbar. */
async function tabEvents() {
  const [text] = handlersAfter('listen("tabs:changed", ');
  // The strip's own state, behind the four things the handler reaches for.
  const state = {
    own: "main",
    tabs: [{ id: "t1", url: "https://example.com/" }],
    selected: "t1",
    asked: [],
    drawn: [],
  };
  const sandbox = {
    translateOn: false,
    toolbarKey: () => {
      const active = state.tabs.find((tab) => tab.id === state.selected);
      return (state.selected || "") + "\n" + (active ? active.url || "" : "");
    },
    setTabs: (payload) => {
      if (payload.window && payload.window !== state.own) return;
      state.tabs = payload.tabs || [];
      state.selected = payload.selected || null;
    },
    invoke: async (command) => {
      state.asked.push(command);
      return command === "translate_state" ? true : null;
    },
    // A list handed in is a list that was read for this redraw; nothing means the cache.
    renderToolbar: (list) => {
      state.drawn.push(list === undefined ? "cached" : "read");
    },
  };
  vm.createContext(sandbox);
  vm.runInContext("globalThis.handler = " + text + ";", sandbox);
  const send = async (payload) => {
    state.asked.length = 0;
    state.drawn.length = 0;
    sandbox.translateOn = false;
    sandbox.handler({ payload });
    await turn();
    return { asked: state.asked.slice(), drawn: state.drawn.slice(), on: sandbox.translateOn };
  };
  const tabs = (...list) => list.map(([id, url]) => ({ id, url }));
  const nothing = { asked: [], drawn: [], on: false };
  const refresh = { asked: ["translate_state"], drawn: ["cached"], on: true };

  // What a busy window sends all day: titles, icons, a tab opened, closed or moved in the
  // background, and the lists of its other windows.
  expect("a tab whose title changed asks nothing", await send({ tabs: tabs(["t1", "https://example.com/"]), selected: "t1" }), nothing);
  expect(
    "a tab opened in the background asks nothing",
    await send({ tabs: tabs(["t1", "https://example.com/"], ["t2", "https://other.test/"]), selected: "t1" }),
    nothing,
  );
  expect(
    "a tab closed in the background asks nothing",
    await send({ tabs: tabs(["t1", "https://example.com/"]), selected: "t1" }),
    nothing,
  );
  expect("a list from another window asks nothing", await send({ window: "second", tabs: tabs(["z1", "https://elsewhere.test/"]), selected: "z1" }), nothing);
  expect(
    "a tab moved in the strip asks nothing",
    await send({ tabs: tabs(["t2", "https://other.test/"], ["t1", "https://example.com/"]), selected: "t1" }),
    nothing,
  );

  // The two things the buttons are drawn from.
  expect(
    "another tab on screen redraws the toolbar",
    await send({ tabs: tabs(["t2", "https://other.test/"], ["t1", "https://example.com/"]), selected: "t2" }),
    refresh,
  );
  expect(
    "the same tab at another address redraws the toolbar",
    await send({ tabs: tabs(["t2", "https://other.test/next"], ["t1", "https://example.com/"]), selected: "t2" }),
    refresh,
  );
  expect(
    "the same tab at the same address asks nothing",
    await send({ tabs: tabs(["t2", "https://other.test/next"], ["t1", "https://example.com/"]), selected: "t2" }),
    nothing,
  );
  expect("losing the last tab redraws the toolbar", await send({ tabs: [], selected: null }), refresh);
  expect("an empty window staying empty asks nothing", await send({ tabs: [], selected: null }), nothing);

  // The list itself still comes from the cache, and only `ext:changed` reads it again.
  expect(
    "an extension change is what reads the list",
    source.includes('listen("ext:changed", guarded(async () => renderToolbar(await invoke("ext_list"))))'),
    true,
  );

  const [zoom] = handlersAfter("window.__mixZoom = ");
  const redrawn = [];
  new Function("renderToolbar", "return (" + zoom + ");")((list) => redrawn.push(list))(1.2);
  expect("a zoom changed from the page redraws the toolbar", redrawn, [undefined]);
}

for (const run of [popup, translate, audio, keydowns, tabEvents]) {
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
console.log("ok   toolbar: a popup opens only the web, translate runs once, the address bar asks once, a tab event only redraws what changed");
