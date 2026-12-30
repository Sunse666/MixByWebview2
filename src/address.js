// What the address bar does with what was typed into it.
//
// One place, because two surfaces ask the question - the chrome strip and the new tab
// page - and they used to answer it differently: the strip turned a search into a search
// engine url, while the new tab page handed the raw text to `tab_navigate`, which rejects
// anything that is not an address. Typing a question there replaced the tab with the
// "not a web address" error page.
//
// `settings` is passed in rather than read here: both callers already have it, and this
// file stays a pure decision about the text.

export const SEARCH_ENGINES = {
  baidu: "https://www.baidu.com/s?wd=",
  bing: "https://www.bing.com/search?q=",
  google: "https://www.google.com/search?q=",
  ddg: "https://duckduckgo.com/?q=",
};

/**
 * Where the app's own pages live, as the webview serves them on this platform.
 *
 * Tauri answers `tauri://localhost` on Linux and macOS and `http://tauri.localhost` on
 * Windows. Naming the Windows one in a link, or in the filter that hides these pages from
 * the sites a reader visited, left every internal page failing with "connection refused"
 * off Windows. Read from the page itself instead of picked by user agent: protocol and
 * host are the two fields every webview serialises the same way for this scheme, where
 * `location.origin` for a non-special scheme is `null` in WebKit.
 */
export const APP_ORIGIN =
  typeof location !== "undefined" && location.protocol && location.host
    ? location.protocol + "//" + location.host
    : "http://tauri.localhost";

/** Whether a url is one of the app's own pages rather than a site the reader visited. */
export function isAppUrl(url) {
  const value = String(url || "").toLowerCase();
  const origin = APP_ORIGIN.toLowerCase();
  if (value === origin || value.startsWith(origin + "/")) return true;
  // A profile copied between Windows and Linux keeps visits recorded under the other
  // platform's name for these same pages; neither form is a site anyone browsed.
  return /^(?:[a-z]+:\/\/tauri\.localhost|tauri:\/\/localhost)(?:[/:?#]|$)/.test(value);
}

/** The app's own pages, by the short name the address bar shows. */
export function internalPage(name) {
  return APP_ORIGIN + "/pages/" + name + ".html";
}

/**
 * Whether a url a page offered may be opened as a tab.
 *
 * A page picks the address of a popup and of the link or picture under the pointer, and
 * nothing checked either: `window.open("file:///C:/Users/…")` put a file from the reader's
 * disk in a tab, and a right-clicked `javascript:` or `data:` address was opened the same
 * way. Only the web and the app's own pages are what a link or a popup may lead to; every
 * other scheme is something the reader has to type or approve themselves.
 */
export function isOpenableUrl(url) {
  const value = String(url || "").trim();
  if (/^https?:\/\//i.test(value)) return true;
  // The app's own pages under the name the other platform gives them; the name this
  // platform uses is http(s) and has already been allowed above.
  return /^tauri:\/\/localhost(?:[/:?#]|$)/i.test(value);
}

/**
 * The url this text asks for, when it is an address.
 *
 * Null means "this is not an address", which is the signal to search instead. Deliberately
 * forgiving about a bare host (`example.com`) and deliberately strict about anything with a
 * space in it, because `rust async` is a question and not a typo'd domain.
 */
export function looksLikeAddress(text) {
  // A backslash is a path separator to the url parser: one typed by accident after a host
  // (`github.com\`) used to become `https://github.com\`, which the webview cannot open.
  // The web's own parsers treat `\` as `/`, so the same reading is applied before deciding.
  const value = (text || "").trim().replace(/\\/g, "/");
  if (!value) return null;
  // Before the scheme test: `mix://` is itself a well formed scheme, so the generic branch
  // used to swallow it and navigate to an address no webview can open. The app's own names
  // are the one case that has to be translated into the app's own origin.
  if (value.startsWith("mix://")) return internalPage(value.slice(6).split("/")[0]);
  if (/^[a-z][a-z0-9+.-]*:\/\//i.test(value)) return value;
  if (value.includes(" ")) return null;

  // Local and intranet addresses before the dotted-name rule, which would otherwise claim
  // an IPv4 literal and force https on it. Everything here is http: these are machines the
  // reader runs, and a dev server has no certificate.
  const local = looksLikeLocalAddress(value);
  if (local) return local;

  if (!value.includes(".")) return null;
  return "https://" + value;
}

/**
 * A host (and optional port) that no public web site would use, as an http url.
 *
 * The cases this exists for are all local or intranet: `localhost`, an IPv4 literal, or a
 * bare name with a port on it. Each of them was previously sent to the search engine, so
 * typing an address the reader runs themselves opened a results page instead.
 *
 * Only the authority is judged - the path, query and fragment are put back unchanged, so
 * `localhost:3000/api?x=1` keeps its way of addressing the request.
 */
function looksLikeLocalAddress(value) {
  const cut = value.search(/[/?#]/);
  const authority = cut < 0 ? value : value.slice(0, cut);
  const rest = cut < 0 ? "" : value.slice(cut);
  if (!authority) return null;

  // An IPv4 literal, with or without a port. Checked first because it contains dots and
  // would otherwise be taken for a hostname and forced onto https.
  const ipv4 = /^(\d{1,3}(?:\.\d{1,3}){3})(?::(\d{1,5}))?$/.exec(authority);
  if (ipv4 && portOk(ipv4[2])) return "http://" + authority + rest;
  if (authority === "localhost") return "http://localhost" + rest;
  // host:port, where the host is a single label, a dotted name or a bracketed IPv6 literal.
  // The port is what makes a bare word unambiguous: `intranet` on its own is a search,
  // `intranet:8080` is an address.
  const ported = /^([a-z0-9][a-z0-9.-]*|\[[0-9a-f:]+\]):(\d{1,5})$/i.exec(authority);
  if (ported && portOk(ported[2])) return "http://" + authority + rest;
  return null;
}

/** A port the networking layer would accept, so a typo is a search and not a bad url. */
function portOk(text) {
  if (text === undefined) return true;
  const port = Number(text);
  return port > 0 && port <= 65535;
}

/**
 * Where to send the reader, whether they typed an address or a question.
 *
 * `custom_search` wins when it holds a `%s`, which is what the row promises: a template
 * the reader supplied is more specific than the engine they picked from a list.
 */
export function addressFor(text, settings) {
  const direct = looksLikeAddress(text);
  if (direct) return direct;
  const query = (text || "").trim();
  const template = ((settings && settings.custom_search) || "").trim();
  if (template.includes("%s")) {
    return template.replace("%s", encodeURIComponent(query));
  }
  const engine = (settings && settings.search_engine) || "baidu";
  const base = SEARCH_ENGINES[engine] || SEARCH_ENGINES.baidu;
  return base + encodeURIComponent(query);
}

/**
 * What committing `text` in the address bar does: the command to call and its arguments.
 *
 * A typed address and a typed search are two different rows in the settings, and "search
 * results open in a new tab" is the one readers trip over: it is the default, and the bar
 * ignored it - Enter navigated the tab in front whatever the row said, and the key a page
 * forwards honoured it for addresses only. Every surface that commits the bar's text asks
 * here, so the answer cannot drift between them again.
 *
 * A suggestion is an address, so it follows `open_address` like any other.
 */
export function commitPlan(text, settings) {
  const asAddress = Boolean(looksLikeAddress(text));
  const kind = asAddress ? "open_address" : "open_search";
  const url = addressFor(text, settings);
  const where = (settings && settings[kind]) || (asAddress ? "current" : "foreground");
  if (where === "background") return { command: "tab_new", args: { url, background: true } };
  if (where === "foreground") return { command: "tab_new", args: { url } };
  return { command: "tab_navigate", args: { url } };
}
