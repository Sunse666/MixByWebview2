// Runs the chrome page's own strip code against a small strip.
//
// The ways the strip can go wrong fail silently: an element left in the document is a tab the
// reader can still see and click, one dropped for good is a tab that never comes back when its
// group is opened again, and a second listener on the strip turns one middle click into two
// actions. A text check cannot see any of that, so the functions are taken from src/app.js as
// they are - the same source the page runs, braces matched - and only the parts that draw a
// tab, animate it or measure the strip are stubbed. What is exercised is the order, the
// cleanup and what a click on a tab sets off.
import { readFileSync } from "node:fs";
import vm from "node:vm";

const source = readFileSync(new URL("../src/app.js", import.meta.url), "utf8");
const problems = [];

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

/** The source of a top-level function declaration. */
function functionSource(name) {
  const marker = `\nfunction ${name}(`;
  const start = source.indexOf(marker);
  if (start < 0) throw new Error(`app.js has no top-level function ${name}`);
  // Past the parameter list.
  let at = source.indexOf("(", start);
  for (let depth = 0; at < source.length; at += 1) {
    if (source[at] === "(") depth += 1;
    else if (source[at] === ")") {
      depth -= 1;
      if (depth === 0) break;
    }
  }
  return source.slice(start + 1, blockEnd(source.indexOf("{", at)));
}

/**
 * Every `addEventListener("auxclick", ...)` the page registers on the strip, as source.
 *
 * The page has two spellings for the strip - the `tabStrip` constant beside it and
 * `document.getElementById("tabs")` inside boot() - and both are looked for, so a listener
 * added to the strip in either place is run by the middle-click cases below.
 */
function stripAuxclickStatements() {
  const needle = 'addEventListener("auxclick"';
  const found = [];
  for (let at = source.indexOf(needle); at >= 0; at = source.indexOf(needle, at + 1)) {
    // The strip as it is spelled right before the call. Read as a pattern rather than by
    // walking back over characters: a comment above `tabStrip` on its own would be walked
    // into as well.
    const on = /(?:document\s*\.\s*getElementById\("tabs"\)|tabStrip)\s*\.\s*$/.exec(
      source.slice(Math.max(0, at - 200), at),
    );
    if (!on) continue;
    const start = at - on[0].length;
    found.push(source.slice(start, blockEnd(source.indexOf("{", at))) + ");");
  }
  return found;
}

class El {
  constructor(tag) {
    this.tagName = String(tag).toUpperCase();
    this.children = [];
    this.parent = null;
    this.listeners = {};
    this.dataset = {};
    this.className = "";
    this.title = "";
    this.style = { setProperty() {} };
    this.classList = {
      add: (name) => { if (!this.className.split(" ").includes(name)) this.className = (this.className + " " + name).trim(); },
      remove: (name) => { this.className = this.className.split(" ").filter((entry) => entry !== name).join(" "); },
      toggle: (name, on) => {
        const want = on === undefined ? !this.classList.contains(name) : on;
        if (want) this.classList.add(name); else this.classList.remove(name);
      },
      contains: (name) => this.className.split(" ").includes(name),
    };
  }
  append(...nodes) {
    for (const node of nodes) {
      if (node.parent) detach(node.parent, node);
      node.parent = this;
      this.children.push(node);
    }
  }
  remove() { if (this.parent) detach(this.parent, this); }
  addEventListener(type, handler) { (this.listeners[type] ||= []).push(handler); }
  closest(selector) {
    const wanted = selector.replace(/^\./, "");
    for (let node = this; node; node = node.parent) {
      if (node.classList && node.classList.contains(wanted)) return node;
    }
    return null;
  }
  querySelector(selector) {
    const wanted = selector.replace(/^\./, "");
    return this.children.find((child) => child.classList.contains(wanted)) || null;
  }
  getBoundingClientRect() { return { left: 0, top: 0, right: 0, bottom: 0, width: 0, height: 0 }; }
}

/** Takes `node` out of `parent`, the way removing or moving a node does. */
function detach(parent, node) {
  const at = parent.children.indexOf(node);
  if (at >= 0) parent.children.splice(at, 1);
  if (node.parent === parent) node.parent = null;
}

/** A strip that moves an element the way the real one does: out of its old place first. */
function makeStrip() {
  return {
    children: [],
    listeners: {},
    moves: 0,
    append(el) {
      this.moves += 1;
      if (el.parent) detach(el.parent, el);
      el.parent = this;
      this.children.push(el);
    },
    insertBefore(el, ref) {
      this.moves += 1;
      if (el.parent) detach(el.parent, el);
      el.parent = this;
      const at = this.children.indexOf(ref);
      this.children.splice(at < 0 ? this.children.length : at, 0, el);
    },
    addEventListener(type, handler) { (this.listeners[type] ||= []).push(handler); },
    closest() { return null; },
  };
}

/** Sends an event from `target` up through its parents, the way a click bubbles. */
function bubble(type, target, init) {
  const event = { type, target, preventDefault() {}, stopPropagation() {}, ...init };
  for (let node = target; node; node = node.parent) {
    for (const handler of (node.listeners[type] || []).slice()) handler(event);
  }
}

const strip = makeStrip();
const left = [];
const sandbox = {
  document: {
    createElement: (tag) => new El(tag),
    getElementById: (id) => (id === "tabs" ? strip : null),
  },
  tabStrip: strip,
  fillTab(el, tab) { el.dataset.id = tab.id; el.dataset.tab = tab.id; el.className = "tab"; },
  enterStrip() {},
  leaveStrip(el) { left.push(el.dataset.id); el.remove(); },
  syncStripScroll() {},
  syncLoading() {},
  slideFrom() {},
};
vm.createContext(sandbox);
vm.runInContext(
  [
    '"use strict";',
    "const tabNodes = new Map();",
    "const calls = [];",
    "let tabs = [];",
    "let groups = [];",
    "let settings = {};",
    'let selected = "";',
    'let stripSignature = "";',
    "let hoverSeq = 0;",
    "let press = null;",
    "let pressPointer = null;",
    "const hoverThumb = null;",
    "function act(command, args) { calls.push([command, args]); return Promise.resolve(); }",
    "function tabById(id) { return { id, pinned: false }; }",
    "function beginTabDrag() {}",
    "function closeOtherTabs() { calls.push(['close_others', {}]); }",
    functionSource("groupOf"),
    functionSource("groupById"),
    functionSource("groupChip"),
    functionSource("placeInStrip"),
    functionSource("wireTab"),
    functionSource("renderTabs"),
    ...stripAuxclickStatements(),
    "globalThis.__api = {",
    "  render: renderTabs,",
    "  nodes: tabNodes,",
    "  calls,",
    "  wire: wireTab,",
    "  setTabs(value) { tabs = value; },",
    "  setGroups(value) { groups = value; },",
    "  setSettings(value) { settings = value; },",
    "  setSelected(value) { selected = value; },",
    "};",
  ].join("\n"),
  sandbox,
  { filename: "app.js" },
);
const api = sandbox.__api;

const tab = (id) => ({ id, title: id, url: `https://example.test/${id}`, alive: true });
const shown = () =>
  strip.children.map((el) => (el.dataset.group ? `g:${el.dataset.group}` : el.dataset.id)).join(",");
const expect = (what, got, want) => {
  if (got !== want) problems.push(`${what}: expected ${want}, got ${got}`);
};
const acted = () => api.calls.map(([command, args]) => command + " " + JSON.stringify(args)).join("; ");

// Three tabs and no group: the strip is the list, in order.
api.setTabs([tab("t1"), tab("t2"), tab("t3")]);
api.setGroups([]);
api.render();
expect("three plain tabs", shown(), "t1,t2,t3");

// t1 and t2 in an open group: the chip, then its members, then what is left.
const group = { id: "g1", name: "G", members: ["t1", "t2"], collapsed: false, color: "#4c8dff" };
api.setGroups([group]);
api.render();
expect("an open group", shown(), "g:g1,t1,t2,t3");

// Nothing moved, so a second render must not touch the document at all: a move between the
// two presses of a double click loses the event.
const moves = strip.moves;
api.render();
expect("an unchanged strip is not rebuilt", strip.moves, moves);

// The same again after a reorder, which is what a render that moved things looks like.
api.setTabs([tab("t3"), tab("t1"), tab("t2")]);
api.render();
expect("a reorder", shown(), "t3,g:g1,t1,t2");
api.setTabs([tab("t1"), tab("t2"), tab("t3")]);
api.render();

// Collapsing the group hides its members: they are out of the document, and the nodes are
// kept so that opening it again brings back the same elements.
const first = api.nodes.get("t1");
const second = api.nodes.get("t2");
group.collapsed = true;
api.render();
expect("a collapsed group", shown(), "g:g1,t3");
expect("a hidden tab keeps its node", api.nodes.has("t1") && api.nodes.has("t2"), true);
if (!strip.children.includes(first) && first.parent) problems.push("a hidden tab is still in the strip");

group.collapsed = false;
api.render();
expect("an opened group", shown(), "g:g1,t1,t2,t3");
expect("the same elements come back", strip.children.includes(first) && strip.children.includes(second), true);

// A tab closed while its group is collapsed is gone for good.
group.collapsed = true;
api.render();
api.setTabs([tab("t1"), tab("t3")]);
api.render();
expect("a tab closed while hidden", shown(), "g:g1,t3");
expect("its node is dropped", api.nodes.has("t2"), false);
expect("and it left the strip", left.join(","), "t2");

// A tab closed while it is showing leaves too, and a group that no longer exists takes its
// chip with it.
group.collapsed = false;
api.render();
api.setTabs([tab("t1")]);
api.setGroups([]);
api.render();
expect("everything closed but one", shown(), "t1");
expect("the chip is dropped", api.nodes.has("group:g1"), false);
expect("the closed tabs left", left.join(","), "t2,t3");

// A middle click on a tab is one handler's business. The tab's own handler follows "a middle
// click on a tab" from the settings, and every auxclick listener the strip registers has to
// leave a click that came from a tab alone. A second listener on the strip used to close the
// tab under the pointer whatever the row said, so "reload" reloaded the tab and then closed
// it, "nothing" closed it, and "close" asked twice.
api.setSelected("t1");
const pill = new El("div");
pill.className = "tab";
pill.dataset.tab = "t1";
api.wire(pill, "t1");
strip.append(pill);
const clickOnTab = (button = 1) => {
  api.calls.length = 0;
  bubble("auxclick", pill, { button });
  return acted();
};
api.setSettings({ tab_middle_click: "close" });
expect("a middle click closes", clickOnTab(), 'tab_close {"id":"t1"}');
api.setSettings({ tab_middle_click: "reload" });
expect("a middle click reloads", clickOnTab(), 'tab_nav {"action":"reload"}');
api.setSettings({ tab_middle_click: "nothing" });
expect("a middle click does nothing", clickOnTab(), "");
api.setSettings({ tab_middle_click: "close" });
expect("a left click is not a middle click", clickOnTab(0), "");
expect("a right click is not a middle click", clickOnTab(2), "");
// The empty part of the strip is the strip's own, and the listener that is there still works.
api.calls.length = 0;
bubble("auxclick", strip, { button: 1 });
expect("a middle click on the empty strip", acted(), 'tab_new {"url":null}');

if (problems.length) {
  for (const problem of problems) console.error("FAIL " + problem);
  process.exit(1);
}
console.log("ok   strip: tabs render, hide and take a middle click once");
