// The reader rebuilds the markup a page hands over; this checks which parts of it survive.
//
//   node scripts/check-reader.mjs
//
// In the app, DOMParser is the webview's own. Node has no HTML parser, so the one below is
// a small stand-in for the cases listed here: tags, attributes, text, comments and
// character references. It is not a browser and does not try to be - what is under test is
// the allowlist in reader.js, not the parsing.
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const VOID = new Set(["br", "hr", "img"]);

function element(tag, attrs = []) {
  return {
    nodeType: 1,
    tagName: tag,
    attributes: attrs,
    childNodes: [],
    append(child) {
      this.childNodes.push(child);
    },
    replaceChildren() {
      this.childNodes = [];
    },
    getAttribute(name) {
      const found = this.attributes.find((attr) => attr.name === name);
      return found ? found.value : null;
    },
    setAttribute(name, value) {
      const found = this.attributes.find((attr) => attr.name === name);
      if (found) found.value = String(value);
      else this.attributes.push({ name, value: String(value) });
    },
  };
}

function text(value) {
  return { nodeType: 3, nodeValue: value };
}

const NAMED = { amp: "&", lt: "<", gt: ">", quot: '"', apos: "'", nbsp: "\u00a0" };

function decode(value) {
  return value
    .replace(/&#x([0-9a-fA-F]{1,6});/g, (_, hex) => String.fromCodePoint(parseInt(hex, 16)))
    .replace(/&#([0-9]{1,7});/g, (_, dec) => String.fromCodePoint(parseInt(dec, 10)))
    .replace(/&(amp|lt|gt|quot|apos|nbsp);/g, (_, name) => NAMED[name]);
}

function parseAttributes(source) {
  const attrs = [];
  const re = /([^\s=/>]+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]*)))?/g;
  let match;
  while ((match = re.exec(source))) {
    const value = match[2] ?? match[3] ?? match[4] ?? "";
    attrs.push({ name: match[1].toLowerCase(), value: decode(value) });
  }
  return attrs;
}

function parse(html) {
  const root = element("body");
  const stack = [root];
  const re = /<!--[\s\S]*?-->|<\/([a-zA-Z][^\s>]*)\s*>|<([a-zA-Z][^\s/>]*)((?:[^>"']|"[^"]*"|'[^']*')*)>/g;
  let last = 0;
  let match;
  while ((match = re.exec(html))) {
    if (match.index > last) stack[stack.length - 1].append(text(decode(html.slice(last, match.index))));
    last = re.lastIndex;
    if (match[1]) {
      const name = match[1].toLowerCase();
      for (let i = stack.length - 1; i > 0; i--) {
        if (stack[i].tagName === name) {
          stack.length = i;
          break;
        }
      }
    } else if (match[2]) {
      const source = match[3] || "";
      const selfClosing = /\/\s*$/.test(source);
      const node = element(match[2].toLowerCase(), parseAttributes(source));
      stack[stack.length - 1].append(node);
      if (!selfClosing && !VOID.has(node.tagName)) stack.push(node);
    }
  }
  if (last < html.length) stack[stack.length - 1].append(text(decode(html.slice(last))));
  return { body: root };
}

function serialize(node) {
  if (node.nodeType === 3) {
    return node.nodeValue.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
  }
  const attrs = node.attributes
    .map((attr) => ` ${attr.name}="${attr.value.replace(/&/g, "&amp;").replace(/"/g, "&quot;")}"`)
    .join("");
  return `<${node.tagName}${attrs}>${node.childNodes.map(serialize).join("")}</${node.tagName}>`;
}

globalThis.document = {
  createElement: (tag) => element(String(tag).toLowerCase()),
  createTextNode: (value) => text(String(value)),
  createDocumentFragment: () => element("#fragment"),
  getElementById: () => element("div"),
  documentElement: element("html"),
  title: "",
};
globalThis.DOMParser = class {
  parseFromString(html) {
    return parse(String(html));
  }
};
globalThis.location = {
  protocol: "http:",
  host: "tauri.localhost",
  origin: "http://tauri.localhost",
  href: "http://tauri.localhost/reader.html",
};
globalThis.window = globalThis;
globalThis.addEventListener = () => {};
globalThis.removeEventListener = () => {};
globalThis.__TAURI__ = {
  core: { invoke: async () => null },
  event: { listen: async () => () => {} },
};

const here = path.dirname(fileURLToPath(import.meta.url));
const { cleanArticle } = await import(
  pathToFileURL(path.join(here, "..", "src", "pages", "reader.js")).href + "?check=" + Date.now()
);
// The page boots when it is imported; give that a moment so nothing it reports is left
// unhandled while the cases run.
await new Promise((resolve) => setTimeout(resolve, 50));

const BASE = "https://example.com/news/1";

const CASES = [
  ["the article itself", "<p>Hello <b>world</b></p>", BASE, "<p>Hello <b>world</b></p>"],
  ["a script and what follows", "<p>a</p><script>alert(1)</script><p>b</p>", BASE, "<p>a</p><p>b</p>"],
  ["an event handler on a picture", '<img src="https://x.test/a.png" onerror="alert(1)" alt="a">', BASE,
    '<img src="https://x.test/a.png" alt="a"></img>'],
  ["a javascript: link", '<a href="javascript:alert(1)">x</a>', BASE, "<a>x</a>"],
  ["a scheme hidden behind a tab", '<a href="jav&#x09;ascript:alert(1)">x</a>', BASE, "<a>x</a>"],
  ["a data: link that carries markup", '<a href="data:text/html,<script>alert(1)</script>">d</a>', BASE, "<a>d</a>"],
  ["a file: link", '<a href="file:///C:/Windows/System32/calc.exe">f</a>', BASE, "<a>f</a>"],
  ["an anchor inside the article", '<a href="#top">t</a>', BASE, '<a href="#top">t</a>'],
  ["a relative link", '<a href="/rel">x</a>', BASE, '<a href="https://example.com/rel">x</a>'],
  ["a protocol-relative picture", '<img src="//cdn.test/a.png">', BASE, '<img src="https://cdn.test/a.png"></img>'],
  ["a relative link with no page to resolve it against", '<a href="/rel">r</a>', undefined, "<a>r</a>"],
  ["a style sheet", "<style>p{color:red}</style><p>x</p>", BASE, "<p>x</p>"],
  ["an embedded frame", '<iframe src="https://evil.test"></iframe><p>y</p>', BASE, "<p>y</p>"],
  ["inline svg", "<svg><desc>x</desc></svg><p>z</p>", BASE, "<p>z</p>"],
  ["a form", '<form><input name="x"><button>go</button></form><p>after</p>', BASE, "<p>after</p>"],
  ["an unknown wrapper", "<section><p>kept</p></section>", BASE, "<p>kept</p>"],
  ["style and class on a block", '<div style="color:red" class="x">t</div>', BASE, "<div>t</div>"],
  ["a table cell", '<table><tr><td colspan="2" onclick="x()">c</td></tr></table>', BASE,
    '<table><tr><td colspan="2">c</td></tr></table>'],
  ["text that looks like markup", "<p>1 &lt; 2 &amp; 3</p>", BASE, "<p>1 &lt; 2 &amp; 3</p>"],
  ["a comment", "<p>a</p><!-- <img src=x onerror=alert(1)> --><p>b</p>", BASE, "<p>a</p><p>b</p>"],
  ["upper-case tags", "<P>upper</P>", BASE, "<p>upper</p>"],
  ["unquoted attributes", "<a href=https://x.test/p title=t>x</a>", BASE, '<a href="https://x.test/p" title="t">x</a>'],
];

let failures = 0;
for (const [name, html, base, expected] of CASES) {
  const got = cleanArticle(html, base).childNodes.map(serialize).join("");
  if (got !== expected) {
    failures += 1;
    console.log(`FAIL reader: ${name}\n     in  ${html}\n     got ${got}\n     want ${expected}`);
  }
}

if (failures) {
  console.log(`${failures} reader case(s) failed`);
  process.exit(1);
}
console.log(`ok   reader: ${CASES.length} cases keep the article and drop the rest`);
