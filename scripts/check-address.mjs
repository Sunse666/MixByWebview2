// Guards the address bar's decision about what was typed: a question goes to the search
// engine, an address is opened, and a backslash from a mis-flipped keyboard is read the
// way the web's url parser reads it instead of being handed to the webview verbatim.
import { looksLikeAddress, addressFor, internalPage, isAppUrl } from "../src/address.js";

const cases = [
  ["github.com", "https://github.com"],
  ["github.com\\", "https://github.com/"],
  ["example.com\\docs\\page", "https://example.com/docs/page"],
  ["https://example.com\\a", "https://example.com/a"],
  ["mix://settings", internalPage("settings")],
  ["localhost:3000/api?x=1", "http://localhost:3000/api?x=1"],
  ["127.0.0.1:8080", "http://127.0.0.1:8080"],
  ["intranet:8080", "http://intranet:8080"],
  ["intranet", null],
  ["rust async", null],
];

let failures = 0;
for (const [typed, expected] of cases) {
  const got = looksLikeAddress(typed);
  if (got !== expected) {
    failures += 1;
    console.error("FAIL address bar: " + JSON.stringify(typed) + " -> " + JSON.stringify(got) + ", expected " + JSON.stringify(expected));
  }
}

const searches = [
  [{ search_engine: "bing" }, "https://www.bing.com/search?q=rust%20async"],
  [{ search_engine: "baidu", custom_search: "https://kagi.com/search?q=%s" }, "https://kagi.com/search?q=rust%20async"],
];
for (const [settings, expected] of searches) {
  const got = addressFor("rust async", settings);
  if (got !== expected) {
    failures += 1;
    console.error("FAIL search: " + JSON.stringify(settings) + " -> " + JSON.stringify(got) + ", expected " + JSON.stringify(expected));
  }
}

// The app's own pages, as this platform names them and as a copied profile from the other
// one still names them; a real site that merely mentions the name is not one of them.
const appUrls = [
  [internalPage("settings"), true],
  ["tauri://localhost/pages/history.html", true],
  ["http://tauri.localhost/pages/downloads.html", true],
  ["https://tauri.localhost:8443/", true],
  ["https://example.com/", false],
  ["https://example.com/?next=tauri://localhost", false],
];
for (const [url, expected] of appUrls) {
  const got = isAppUrl(url);
  if (got !== expected) {
    failures += 1;
    console.error("FAIL app url: " + JSON.stringify(url) + " -> " + JSON.stringify(got));
  }
}

if (failures) process.exit(1);
console.log("ok   address bar");
