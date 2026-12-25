// Reports screen strings that have no entry in the zh dictionary, and dictionary entries
// that nothing can ever show.
//
//   node scripts/check-i18n.js
//
// The i18n table is keyed by the English text, so a missing entry fails silently at
// runtime - this script is the check that makes it visible.
//
// "Used" is deliberately generous: a key counts as used when it appears inside t(...) or
// when the same string appears anywhere in the sources as a literal. Text is often
// translated through a variable (t(label) over a list of labels, menu definitions passed
// around as data), and a narrower rule would report those as dead and invite their
// deletion. Exits 1 when something is missing or defined more than once, so it can gate
// a release.

const fs = require("fs");
const path = require("path");

const root = path.join(__dirname, "..");
const src = path.join(root, "src");

const dict = new Set();
const seen = new Map();
const duplicates = [];
const repeats = [];
const i18n = fs.readFileSync(path.join(src, "i18n.js"), "utf8");
let lineNumber = 0;
for (const line of i18n.split(/\r?\n/)) {
  lineNumber += 1;
  // Keys are either quoted ("Close tab") or bare identifiers (Settings).
  // A long key is wrapped: the key sits on one line and its value on the next, so the
  // value is matched only when it is on this line. The duplicate test compares values,
  // and a wrapped entry is compared by its key alone.
  const match = /^\s*(?:"((?:[^"\\]|\\.)*)"|([A-Za-z_$][\w$]*))\s*:/.exec(line);
  if (!match) continue;
  const key = match[1] !== undefined ? match[1] : match[2];
  const inline = /:\s*("(?:[^"\\]|\\.)*")/.exec(line);
  dict.add(key);
  // An object literal keeps the last value for a repeated key, so a second entry is not a
  // harmless repeat unless it says the same thing. Three of these had drifted apart while
  // the check stayed green, and the one that won was whichever happened to come second.
  const value = inline ? inline[1] : null;
  if (seen.has(key)) {
    const first = seen.get(key);
    if (first.value && value && first.value !== value) {
      duplicates.push(
        '"' + key + '"  line ' + first.line + ' ' + first.value + '  vs  line ' + lineNumber + ' ' + value,
      );
    } else {
      // Even an identical second entry is dead weight that drifts the moment one copy is
      // edited, so it fails the check instead of quietly piling up.
      repeats.push('"' + key + '"  lines ' + first.line + " and " + lineNumber);
    }
  } else {
    seen.set(key, { line: lineNumber, value });
  }
}

const files = [];
const walk = (dir) => {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) walk(full);
    else if (/\.(js|html)$/.test(entry.name)) files.push(full);
  }
};
walk(src);
// The injected script is JavaScript too, and some of its status text is translated by the
// page through a variable ("no translatable text" and the like), so it is scanned for
// literals alongside the pages.
(function walkInjected(dir) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) walkInjected(full);
    else if (entry.name.endsWith(".js")) files.push(full);
  }
})(path.join(root, "src-tauri", "src", "injected"));
// The Rust side holds strings the pages translate through a variable: translation status,
// script injection timing, download state. Without them the report calls live entries dead.
const rustFiles = [];
(function walkRust(dir) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) walkRust(full);
    else if (entry.name.endsWith(".rs")) rustFiles.push(full);
  }
})(path.join(root, "src-tauri", "src"));

const calls = new Map();
const literals = new Set();

// Escapes are decoded so a key written with \u sequences still matches the dictionary.
const escapeMap = { n: "\n", r: "\r", t: "\t", b: "\b", f: "\f", v: "\v", "0": "\0" };
const unescape = (value) =>
  value.replace(/\\(u[0-9a-fA-F]{4}|x[0-9a-fA-F]{2}|[\s\S])/g, (whole, body) => {
    if (body.length === 5 && body[0] === "u") {
      return String.fromCharCode(parseInt(body.slice(1), 16));
    }
    if (body.length === 3 && body[0] === "x") {
      return String.fromCharCode(parseInt(body.slice(1), 16));
    }
    return Object.prototype.hasOwnProperty.call(escapeMap, body) ? escapeMap[body] : body;
  });

// Strings are collected with a small scanner rather than a quote regex: an apostrophe in a
// comment used to open a single-quoted span that hid real strings for the rest of the file,
// and a string inside a `${...}` template expression stayed part of the template text and
// was never seen as a literal. The same pass blanks comments out of the code so a
// `t("...")` inside one is not counted, and skips regex literals so a quote in `/"/` cannot
// open a string.
function scanJavaScript(text) {
  const found = new Set();
  const code = [];
  const n = text.length;
  let i = 0;

  const skipLineComment = () => {
    while (i < n && text[i] !== "\n") i += 1;
  };
  const skipBlockComment = () => {
    i += 2;
    while (i < n && !(text[i] === "*" && text[i + 1] === "/")) i += 1;
    i = Math.min(n, i + 2);
  };
  const skipRegex = () => {
    i += 1;
    let inClass = false;
    while (i < n) {
      const c = text[i];
      if (c === "\\") {
        i += 2;
        continue;
      }
      if (c === "[") inClass = true;
      else if (c === "]") inClass = false;
      else if (c === "/" && !inClass) {
        i += 1;
        break;
      } else if (c === "\n") break;
      i += 1;
    }
  };

  // Reads a string literal whose opening quote is at i, adds its value and moves past it.
  const readString = () => {
    const quote = text[i];
    i += 1;
    let raw = "";
    while (i < n && text[i] !== quote) {
      if (text[i] === "\\" && i + 1 < n) {
        raw += text[i] + text[i + 1];
        i += 2;
        continue;
      }
      if (text[i] === "\n") break;
      raw += text[i];
      i += 1;
    }
    if (i < n && text[i] === quote) i += 1;
    found.add(unescape(raw));
  };

  // A template literal: each static chunk is a value of its own, and every `${...}`
  // expression is scanned as code so a `t("label")` written inside one still counts.
  const readTemplate = () => {
    i += 1;
    let chunk = "";
    while (i < n) {
      const c = text[i];
      if (c === "\\" && i + 1 < n) {
        chunk += c + text[i + 1];
        i += 2;
        continue;
      }
      if (c === "`") {
        i += 1;
        found.add(unescape(chunk));
        return;
      }
      if (c === "$" && text[i + 1] === "{") {
        found.add(unescape(chunk));
        chunk = "";
        i += 2;
        scanExpression();
        continue;
      }
      chunk += c;
      i += 1;
    }
    found.add(unescape(chunk));
  };

  // Scans the inside of a `${...}` up to and including its closing brace.
  const scanExpression = () => {
    let depth = 1;
    let prev = "";
    while (i < n && depth > 0) {
      const c = text[i];
      if (c === "/" && text[i + 1] === "/") {
        skipLineComment();
        continue;
      }
      if (c === "/" && text[i + 1] === "*") {
        skipBlockComment();
        continue;
      }
      if (c === '"' || c === "'") {
        readString();
        prev = c;
        continue;
      }
      if (c === "`") {
        readTemplate();
        prev = "`";
        continue;
      }
      if (c === "/" && prev && "(=,:[!&|?{};+-*%<>~^".includes(prev)) {
        skipRegex();
        prev = "/";
        continue;
      }
      if (c === "{") depth += 1;
      else if (c === "}") {
        depth -= 1;
        i += 1;
        continue;
      }
      if (!/\s/.test(c)) prev = c;
      i += 1;
    }
  };

  let prev = "";
  while (i < n) {
    const c = text[i];
    if (c === "/" && text[i + 1] === "/") {
      skipLineComment();
      code.push(" ");
      continue;
    }
    if (c === "/" && text[i + 1] === "*") {
      skipBlockComment();
      code.push(" ");
      continue;
    }
    if (c === '"' || c === "'") {
      const start = i;
      readString();
      code.push(text.slice(start, i));
      prev = c;
      continue;
    }
    if (c === "`") {
      const start = i;
      readTemplate();
      code.push(text.slice(start, i));
      prev = "`";
      continue;
    }
    if (c === "/" && prev && "(=,:[!&|?{};+-*%<>~^".includes(prev)) {
      const start = i;
      skipRegex();
      code.push(text.slice(start, i));
      prev = "/";
      continue;
    }
    code.push(c);
    if (!/\s/.test(c)) prev = c;
    i += 1;
  }
  return { code: code.join(""), literals: found };
}

// In HTML every quoted attribute value is a literal, and so is the text between tags: a
// script reading `textContent` and handing it to t() names a key that appears in no quoted
// string on the page.
function scanHtml(text) {
  const found = new Set();
  for (const raw of text.match(/"(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*'/g) || []) {
    found.add(unescape(raw.slice(1, -1)));
  }
  const withoutBlocks = text.replace(/<(script|style)\b[\s\S]*?<\/\1>/gi, " ");
  for (const chunk of withoutBlocks.split(/<[^>]*>/)) {
    for (const line of chunk.split(/\r?\n/)) {
      const value = line.replace(/&[a-zA-Z#0-9]+;/g, " ").trim();
      if (value) found.add(value);
    }
  }
  return found;
}

for (const file of files) {
  if (file.endsWith(path.sep + "i18n.js")) continue;
  const raw = fs.readFileSync(file, "utf8");
  let text = raw;

  if (file.endsWith(".html")) {
    for (const value of scanHtml(raw)) literals.add(value);
  } else {
    const scanned = scanJavaScript(raw);
    text = scanned.code;
    for (const value of scanned.literals) literals.add(value);
  }

  const re = /\bt\(\s*(?:"((?:[^"\\]|\\.)*)"|'((?:[^'\\]|\\.)*)')\s*\)/g;
  let match;
  while ((match = re.exec(text))) {
    const key = unescape(match[1] !== undefined ? match[1] : match[2]);
    if (!key) continue;
    if (!calls.has(key)) calls.set(key, new Set());
    calls.get(key).add(path.relative(root, file));
  }

  // `switchRow("A label", "setting")` hands its label to `t()` as a variable, inside a helper
  // this scan does not follow. The label is a screen string all the same, and several went
  // out untranslated because nothing here was looking at that argument.
  const switchRow = /\bswitchRow\(\s*"((?:[^"\\]|\\.)*)"|\bswitchRow\(\s*'((?:[^'\\]|\\.)*)'/g;
  while ((match = switchRow.exec(text))) {
    const key = unescape(match[1] !== undefined ? match[1] : match[2]);
    if (!key) continue;
    if (!calls.has(key)) calls.set(key, new Set());
    calls.get(key).add(path.relative(root, file));
  }
  // Markup names its static text in an attribute (see applyStatic in i18n.js) instead of
  // calling t(), so a name without an entry is the same silent gap as a missing t() call.
  if (file.endsWith(".html")) {
    const attr = /data-i18n(?:-title|-placeholder)?="([^"]+)"/g;
    while ((match = attr.exec(text))) {
      const key = unescape(match[1]);
      if (!key) continue;
      if (!calls.has(key)) calls.set(key, new Set());
      calls.get(key).add(path.relative(root, file));
    }
  }
}

// Rust strings reach the pages through a variable as well. A quote regex cannot read a Rust
// file: a char literal such as `Some('"')` puts a bare double quote between the real string
// literals and every pairing after it shifts, which reported live error strings as unused.
// This scanner understands comments, normal and raw strings, byte strings and char
// literals versus lifetimes.
function scanRust(text) {
  const found = new Set();
  const n = text.length;
  let i = 0;

  while (i < n) {
    const c = text[i];
    if (c === "/" && text[i + 1] === "/") {
      while (i < n && text[i] !== "\n") i += 1;
      continue;
    }
    if (c === "/" && text[i + 1] === "*") {
      let depth = 1;
      i += 2;
      while (i < n && depth > 0) {
        if (text[i] === "/" && text[i + 1] === "*") {
          depth += 1;
          i += 2;
        } else if (text[i] === "*" && text[i + 1] === "/") {
          depth -= 1;
          i += 2;
        } else {
          i += 1;
        }
      }
      continue;
    }
    const rawOpen = /^(?:b?r)(#*)"/.exec(text.slice(i, i + 32));
    if (rawOpen) {
      const close = '"' + rawOpen[1];
      const start = i + rawOpen[0].length;
      const end = text.indexOf(close, start);
      if (end < 0) break;
      found.add(unescape(text.slice(start, end)));
      i = end + close.length;
      continue;
    }
    if ((c === "b" || c === "c") && text[i + 1] === '"') {
      i += 1;
      continue;
    }
    if (c === '"') {
      let j = i + 1;
      let value = "";
      while (j < n && text[j] !== '"') {
        if (text[j] === "\\" && j + 1 < n) {
          value += text[j] + text[j + 1];
          j += 2;
          continue;
        }
        value += text[j];
        j += 1;
      }
      found.add(unescape(value));
      i = j + 1;
      continue;
    }
    if (c === "'" || ((c === "b" || c === "c") && text[i + 1] === "'")) {
      // A char literal closes one or two characters ahead; anything else after a tick is a
      // lifetime, which carries no value.
      if (c !== "'") i += 1;
      if (text[i + 1] === "\\") {
        let j = i + 2;
        while (j < n && text[j] !== "'") j += 1;
        i = j + 1;
      } else if (i + 2 < n && text[i + 2] === "'") {
        i += 3;
      } else {
        i += 1;
      }
      continue;
    }
    i += 1;
  }
  return found;
}

for (const file of rustFiles) {
  const text = fs.readFileSync(file, "utf8");
  for (const value of scanRust(text)) literals.add(value);
}

const used = new Set([...calls.keys()].filter((key) => dict.has(key)));
for (const key of dict) {
  if (literals.has(key)) used.add(key);
}

const missing = [...calls.keys()].filter((key) => !dict.has(key)).sort();
const unused = [...dict].filter((key) => !used.has(key)).sort();

console.log("keys in dictionary: " + dict.size);
console.log("keys used by the ui:  " + used.size);
console.log("");
if (missing.length) {
  console.log("missing " + missing.length + ":");
  for (const key of missing) console.log('  "' + key + '"  <- ' + [...calls.get(key)].join(", "));
  console.log("");
} else {
  console.log("no missing keys");
}
if (unused.length) {
  // A hint, not a to-do list. The scan sees string literals in the pages, the injected
  // script, HTML text nodes and Rust sources, so a key left here is not written anywhere;
  // it can still be reached if the value is assembled at runtime or comes from user data
  // (a userscript's `@run-at`), which the scan cannot know about. Check before removing.
  console.log("dictionary entries no page mentions: " + unused.length + " (check before removing)");
  for (const key of unused) console.log('  "' + key + '"');
}
if (duplicates.length) {
  console.log("");
  console.log("a key is defined twice with different values (" + duplicates.length + "):");
  for (const entry of duplicates) console.log("  " + entry);
}
if (repeats.length) {
  console.log("");
  console.log("a key is defined more than once (" + repeats.length + "):");
  for (const entry of repeats) console.log("  " + entry);
}
process.exit(missing.length || duplicates.length || repeats.length ? 1 : 0);