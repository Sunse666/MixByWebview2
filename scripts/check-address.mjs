// Guards the address bar's decision about what was typed: a question goes to the search
// engine, an address is opened, and a backslash from a mis-flipped keyboard is read the
// way the web's url parser reads it instead of being handed to the webview verbatim.
import { looksLikeAddress, addressFor, commitPlan, internalPage, isAppUrl, isOpenableUrl } from "../src/address.js";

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

// What a page may have opened as a tab: a popup's address and the link under the pointer are
// the page's to choose, so only the web and the app's own pages count. A scheme that reads
// the reader's disk or runs the page's own script is not one of them, however it is spelled.
const openable = [
  ["https://example.com/a?b=c#d", true],
  ["http://example.com", true],
  ["HTTPS://EXAMPLE.COM/x", true],
  ["  https://example.com  ", true],
  [internalPage("settings"), true],
  ["tauri://localhost/pages/history.html", true],
  ["file:///C:/Users/me/tax.pdf", false],
  ["FILE:///C:/Users/me/tax.pdf", false],
  ["javascript:alert(1)", false],
  ["javascript://tauri.localhost/%0aalert(1)", false],
  ["data:text/html,<script>alert(1)</script>", false],
  ["about:blank", false],
  ["blob:https://example.com/abc", false],
  ["view-source:https://example.com", false],
  ["chrome://settings", false],
  ["magnet:?xt=urn:btih:abc", false],
  ["//example.com/a", false],
  ["https:/example.com", false],
  ["", false],
  [null, false],
];
for (const [url, expected] of openable) {
  const got = isOpenableUrl(url);
  if (got !== expected) {
    failures += 1;
    console.error("FAIL openable: " + JSON.stringify(url) + " -> " + JSON.stringify(got));
  }
}

// Committing the bar's text follows the row that covers it: an address "open_address", a
// search "open_search". Enter in the field, the key a page forwards and a suggestion clicked
// in the overlay all ask this one function, so the default - search results open in a new
// tab - holds wherever the reader commits from.
const search = "https://www.baidu.com/s?wd=rust%20async";
const commits = [
  ["rust async", {}, "tab_new", { url: search }],
  ["rust async", { open_search: "current" }, "tab_navigate", { url: search }],
  ["rust async", { open_search: "background" }, "tab_new", { url: search, background: true }],
  ["rust async", { open_address: "foreground" }, "tab_new", { url: search }],
  ["github.com", {}, "tab_navigate", { url: "https://github.com" }],
  ["github.com", { open_address: "foreground" }, "tab_new", { url: "https://github.com" }],
  ["github.com", { open_address: "background" }, "tab_new", { url: "https://github.com", background: true }],
  ["github.com", { open_search: "foreground" }, "tab_navigate", { url: "https://github.com" }],
];
for (const [typed, settings, command, args] of commits) {
  const got = commitPlan(typed, settings);
  if (got.command !== command || JSON.stringify(got.args) !== JSON.stringify(args)) {
    failures += 1;
    console.error("FAIL commit: " + JSON.stringify([typed, settings]) + " -> " + JSON.stringify(got) + ", expected " + command + " " + JSON.stringify(args));
  }
}

if (failures) process.exit(1);
console.log("ok   address bar");
