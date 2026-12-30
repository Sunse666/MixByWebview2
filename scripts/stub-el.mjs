// The smallest element a Mix page needs, shared by the fixtures that run real pages:
// `check-downloads.mjs`, `check-menus.mjs` and `check-history.mjs`.
//
// It records what a page did to it - children in order, listeners, `hidden`, the style
// properties a page sets - and answers the few things a page asks of an element. What it
// deliberately does not do is measure: every box reports zero, because a fixture that
// pretends to have a layout ends up testing its own numbers.

export class El {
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
    this.attrs = {};
    this.className = "";
    this.textContent = "";
    this.value = "";
    this.title = "";
    this.hidden = false;
    this.disabled = false;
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
  setAttribute(name, value) { this.attrs[name] = String(value); }
  getAttribute(name) { return name in this.attrs ? this.attrs[name] : null; }
  click() { this.dispatch("click"); }
  /** Runs the listeners for `type`, with the event a pointer or key press would carry. */
  dispatch(type, extra = {}) {
    const event = { type, target: this, preventDefault() {}, stopPropagation() {}, ...extra };
    for (const handler of (this.listeners[type] || []).slice()) handler(event);
    return event;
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
  get isConnected() { return this.parent !== null; }
}

/** What a node holds, as one line: for a failure that says a panel is empty. */
export function outline(node) {
  return `${node.tagName.toLowerCase()}.${node.className}` +
    (node.children.length ? "(" + node.children.map(outline).join(" ") + ")" : "");
}

/** The direct children of `list` that carry `className`. */
export function rowsOf(list, className) {
  return list.children.filter((el) => el.classList.contains(className));
}
