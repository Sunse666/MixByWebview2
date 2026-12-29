// Checks the two halves of shortcut forwarding that live in different languages: the
// JavaScript that signs a forwarded key or gesture (src-tauri/src/injected/proof.js) against
// the answer the Rust test in src/gesture.rs asserts, and the key table the backend answers
// by against the one the settings page shows.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const problems = [];
const check = (ok, what) => {
  if (!ok) problems.push(what);
};

// The script is a fragment pasted into the wrapper the page gets, so it is evaluated the
// way the wrapper evaluates it: inside a function, with the key as a variable.
const source = readFileSync(join(root, "src-tauri/src/injected/proof.js"), "utf8");
const KEY = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
const load = (secretHex) =>
  new Function(
    "window",
    "__mixSecretHex",
    source +
      "\nreturn { __mixBytes, __mixHex, __mixHmac, __mixMessage, __mixProof, __mixDoc, seq: function () { return __mixSeq; } };",
  )({ crypto: globalThis.crypto }, secretHex);

const hex = (bytes) => Buffer.from(bytes).toString("hex");
const fromHex = (text) => Uint8Array.from(Buffer.from(text, "hex"));
const page = load(KEY);
const mac = (key, text) => hex(page.__mixHmac(fromHex(key), page.__mixBytes(text)));

// RFC 4231, cases 1, 2 and 6.
for (const [key, text, want] of [
  ["0b".repeat(20), "Hi There", "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"],
  [
    Buffer.from("Jefe").toString("hex"),
    "what do ya want for nothing?",
    "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843",
  ],
  [
    "aa".repeat(131),
    "Test Using Larger Than Block-Size Key - Hash Key First",
    "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54",
  ],
]) {
  const got = mac(key, text);
  check(got === want, `HMAC-SHA256 of ${JSON.stringify(text)} is ${got}`);
}

// The message and the signature `the_injected_script_signs_the_same_bytes` in
// src-tauri/src/gesture.rs asserts. If either side changes its format, this fails.
const message = page.__mixMessage("0123456789abcdef0123456789abcdef", 1, "shortcut", "ctrl+t");
check(
  message === "mix/1\n0123456789abcdef0123456789abcdef\n1\nshortcut\nctrl+t",
  `the signed message is ${JSON.stringify(message)}`,
);
const signature = mac(KEY, message);
check(
  signature === "2dfb15a73f13edd8099d90b72389421c8f72843a248d219bc9b4ea3ce9443aa8",
  `the signature is ${signature}`,
);

// A proof per request: the same random doc for the whole document, counters that only go
// up, and a signature over the arguments the request is for.
const first = page.__mixProof("shortcut", "ctrl+t");
const second = page.__mixProof("shortcut", "ctrl+w");
check(/^[0-9a-f]{32}$/.test(first.doc), `doc is ${JSON.stringify(first.doc)}`);
check(first.doc === second.doc, "two proofs of one document carry different docs");
check(first.seq === 1 && second.seq === 2, `counters are ${first.seq} and ${second.seq}`);
check(/^[0-9a-f]{64}$/.test(first.mac), `mac is ${JSON.stringify(first.mac)}`);
check(
  first.mac === mac(KEY, `mix/1\n${first.doc}\n1\nshortcut\nctrl+t`),
  "the proof is not the signature of its own request",
);
check(
  first.mac !== mac(KEY, `mix/1\n${first.doc}\n1\nshortcut\nctrl+w`),
  "a proof for one combination is a proof for another",
);
check(load(KEY).__mixDoc !== first.doc, "two documents picked the same doc");

// The key table: what the settings page offers is what the backend answers by.
const rust = readFileSync(join(root, "src-tauri/src/tabs.rs"), "utf8");
const block = rust.match(/pub const DEFAULT_COMBOS: &\[\(&str, &str\)\] = &\[([\s\S]*?)\n\];/);
if (!block) {
  problems.push("DEFAULT_COMBOS was not found in src-tauri/src/tabs.rs");
} else {
  const combos = new Map(
    [...block[1].matchAll(/\("([^"]+)",\s*"([^"]+)"\)/g)].map((match) => [match[1], match[2]]),
  );
  const { SHORTCUT_ACTIONS, SHORTCUT_DEFAULTS, DEFAULT_COMBOS, boundCombos, comboOf } =
    await import(pathToFileURL(join(root, "src/shortcuts.js")).href);
  for (const [action, combo] of Object.entries(SHORTCUT_DEFAULTS)) {
    check(
      combos.get(combo) === action,
      `the settings page offers ${action} on ${combo}, the backend answers ${combos.get(combo)}`,
    );
  }
  for (const action of Object.keys(SHORTCUT_ACTIONS)) {
    check(
      [...combos.values()].includes(action),
      `${action} is offered in the settings page but bound to nothing`,
    );
  }
  const seen = new Set();
  for (const combo of combos.keys()) {
    check(!seen.has(combo), `DEFAULT_COMBOS lists ${combo} twice`);
    seen.add(combo);
  }

  // The chrome page reads the whole table from src/shortcuts.js to tell which keys are
  // bound at all, so a default it does not know is a key that does nothing while the strip
  // has the keyboard - and one it invented is a key it swallows for nothing.
  const backend = [...combos].map(([combo, action]) => [combo, action]);
  check(
    JSON.stringify(DEFAULT_COMBOS) === JSON.stringify(backend),
    `src/shortcuts.js lists ${JSON.stringify(DEFAULT_COMBOS)}, the backend lists ${JSON.stringify(backend)}`,
  );

  // Bound combinations follow the reader's choices the way the backend's `key_combos` does:
  // a rebound action answers to the new combination only, a default somebody claimed
  // belongs to the override, and an action saved with an empty combination answers to
  // nothing.
  const all = DEFAULT_COMBOS.map(([combo]) => combo);
  check(
    JSON.stringify(boundCombos({})) === JSON.stringify(all),
    "with nothing rebound every default is bound",
  );
  const moved = boundCombos({ shortcuts: { new_tab: "ctrl+alt+t" } });
  check(moved.includes("ctrl+alt+t") && !moved.includes("ctrl+t"), "a rebound action moved");
  const claimed = boundCombos({ shortcuts: { close_tab: "ctrl+t" } });
  check(
    claimed.filter((combo) => combo === "ctrl+t").length === 1 && !claimed.includes("ctrl+w"),
    "a default an override claims is not listed twice",
  );
  check(
    !boundCombos({ shortcuts: { new_tab: "" } }).includes("ctrl+t"),
    "an action saved with an empty combination answers to nothing",
  );

  // The strip and a site have to spell a combination the same way, or one of them misses
  // every row of the table: the same events go through both and must come out identical.
  const forwarder = readFileSync(join(root, "src-tauri/src/injected/forwarder.js"), "utf8");
  const starts = forwarder.indexOf("var comboOf = function (event) {");
  const ends = forwarder.indexOf("\n  };", starts);
  if (starts < 0 || ends < 0) {
    problems.push("comboOf was not found in src-tauri/src/injected/forwarder.js");
  } else {
    const inPage = new Function(
      "return (" + forwarder.slice(forwarder.indexOf("function", starts), ends + 4) + ")",
    )();
    let mismatches = 0;
    for (const key of ["t", "T", "=", "+", "-", "0", "Tab", "F11", "Escape", " ", "a", "ArrowLeft"]) {
      for (let flags = 0; flags < 16; flags += 1) {
        const event = {
          key,
          ctrlKey: Boolean(flags & 1),
          metaKey: Boolean(flags & 2),
          altKey: Boolean(flags & 4),
          shiftKey: Boolean(flags & 8),
        };
        if (comboOf(event) !== inPage(event)) mismatches += 1;
      }
    }
    check(mismatches === 0, `${mismatches} key events are spelled differently by the strip and by a page`);
  }
}

// The strip's keydown listener forwards the combination and lets the backend say what it
// means. A table of actions in there again would be the same bug under a new name; the
// other callers that name an action (a toolbar button, the strip's middle click) are not
// keys and are left alone.
const strip = readFileSync(join(root, "src/app.js"), "utf8");
const keydown = strip.match(/window\.addEventListener\("keydown", \(event\) => \{([\s\S]*?)\n {2}\}, true\);/);
check(
  Boolean(keydown) &&
    keydown[1].includes("comboOf(event)") &&
    keydown[1].includes('act("shortcut", { combo })') &&
    !keydown[1].includes("{ action"),
  "app.js's keydown listener must send the combination the backend resolves, and name no action",
);

if (problems.length) {
  for (const problem of problems) console.error("FAIL " + problem);
  console.error(problems.length + " problem(s) in the shortcut forwarding");
  process.exit(1);
}
console.log("ok   shortcut forwarding: proof.js matches gesture.rs, key table matches the settings page");
