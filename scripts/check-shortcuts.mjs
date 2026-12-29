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
  const { SHORTCUT_ACTIONS, SHORTCUT_DEFAULTS } = await import(
    pathToFileURL(join(root, "src/pages/settings/tables.js")).href
  );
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
}

if (problems.length) {
  for (const problem of problems) console.error("FAIL " + problem);
  console.error(problems.length + " problem(s) in the shortcut forwarding");
  process.exit(1);
}
console.log("ok   shortcut forwarding: proof.js matches gesture.rs, key table matches the settings page");
