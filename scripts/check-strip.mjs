// Runs the chrome page's own renderTabs() against a small strip.
//
// Both ways the strip can go wrong fail silently: an element left in the document is a tab
// the reader can still see and click, and one dropped for good is a tab that never comes back
// when its group is opened again. A text check cannot see either, so the functions are taken
// from src/app.js as they are - the same source the page runs, braces matched - and only the
// parts that draw a tab, animate it or measure the strip are stubbed. What is exercised is
// the order and the cleanup.
import { readFileSync } from "node:fs";
import vm from "node:vm";

const source = readFileSync(new URL("../src/app.js", import.meta.url), "utf8");
const problems = [];

/** The source of a top-level function declaration, braces matched. */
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
  const body = source.indexOf("{", at);
  let braces = 0;
  for (let i = body; i < source.length; i += 1) {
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
      if (braces === 0) return source.slice(start + 1, i + 1);
    }
  }
  throw new Error(`app.js function ${name} never closes`);
}

class El {
  constructor(tag) {
    this.tagName = String(tag).toUpperCase();
    this.children = [];
    this.parent = null;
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
  addEventListener() {}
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
  };
}

const strip = makeStrip();
const left = [];
const sandbox = {
  document: { createElement: (tag) => new El(tag) },
  tabStrip: strip,
  wireTab(el, id) { el.dataset.id = id; },
  fillTab(el, tab) { el.dataset.id = tab.id; },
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
    "let tabs = [];",
    "let groups = [];",
    'let stripSignature = "";',
    functionSource("groupOf"),
    functionSource("groupById"),
    functionSource("groupChip"),
    functionSource("placeInStrip"),
    functionSource("renderTabs"),
    "globalThis.__api = {",
    "  render: renderTabs,",
    "  nodes: tabNodes,",
    "  setTabs(value) { tabs = value; },",
    "  setGroups(value) { groups = value; },",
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

if (problems.length) {
  for (const problem of problems) console.error("FAIL " + problem);
  process.exit(1);
}
console.log("ok   strip: renderTabs orders, hides and restores the right elements");
