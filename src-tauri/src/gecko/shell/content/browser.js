// Window script of the Mix Gecko host (chrome://app/content/browser.xhtml).
//
// The host runs inside an official Firefox ESR build that Mix starts with -app. It owns a
// stack of remote <browser> elements - one per tab, created here and switched by making
// the selected one visible - loads unpacked extensions for the session and talks to Mix
// over a local HTTP channel: commands are long-polled from Mix, events are posted to it.
//
// The pages run in the extension process (remoteType="extension"), so a page an extension
// opens is a privileged extension page; ordinary pages share that process.

"use strict";

const POLL_TIMEOUT_MS = 30000;
const MAX_CHANNEL_FAILURES = 6;
const MAX_CONSOLE_MESSAGES = 200;
const OFFSCREEN = -32000;

const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));

function readEnv(name) {
  try {
    return Services.env.get(name) || "";
  } catch (e) {
    return "";
  }
}

const config = {
  url: readEnv("MIX_GECKO_URL").replace(/\/+$/, ""),
  token: readEnv("MIX_GECKO_TOKEN"),
  title: readEnv("MIX_GECKO_WINDOW") || "Mix Gecko",
  home: readEnv("MIX_GECKO_HOME"),
  tabs: [],
  extensions: [],
  logFile: readEnv("MIX_GECKO_LOG"),
};

let configError = "";
try {
  const raw = readEnv("MIX_GECKO_TABS");
  if (raw) {
    const list = JSON.parse(raw);
    if (!Array.isArray(list)) {
      throw new Error("not a list");
    }
    for (const entry of list) {
      if (entry && typeof entry.tab === "string" && entry.tab) {
        config.tabs.push({
          tab: entry.tab,
          url: typeof entry.url === "string" ? entry.url : "",
          active: !!entry.active,
        });
      }
    }
  }
} catch (e) {
  configError = String(e);
}
try {
  const list = JSON.parse(readEnv("MIX_GECKO_EXTENSIONS") || "[]");
  if (Array.isArray(list)) {
    config.extensions = list.filter(entry => typeof entry === "string" && entry);
  }
} catch (e) {
  configError = configError || String(e);
}

// Mix finds the window by this title and turns it into a child window; the title carries a
// token that is unique to the run, so no other window can be picked up by mistake. The
// window is created as a top-level window, so it is parked off the virtual screen until Mix
// has embedded it and the flash of a second window on screen is avoided.
document.title = config.title;
try {
  window.moveTo(OFFSCREEN, OFFSCREEN);
} catch (e) {
  // the window manager may refuse
}

let tabsEl = null;
let viewsEl = null;
let channelOpen = false;
let logStream = null;
const queued = [];
const installed = new Map();
const apiCalls = new Map();

// The tabs of this host, by the id Mix knows them by. One <browser> per tab lives in the
// stack and only the selected one is shown; the hidden <tabs> element gives the extension
// APIs real tab elements to watch for their events.
const hostTabs = new Map();
const tabByNative = new WeakMap();
let activeTab = null;
let nextTabNumber = 1;

// ---------------------------------------------------------------------------------------
// Logging and the channel to Mix
// ---------------------------------------------------------------------------------------

function openLogFile() {
  if (!config.logFile) {
    return;
  }
  try {
    const file = Cc["@mozilla.org/file/local;1"].createInstance(Ci.nsIFile);
    file.initWithPath(config.logFile);
    logStream = Cc["@mozilla.org/network/file-output-stream;1"].createInstance(
      Ci.nsIFileOutputStream
    );
    // WRONLY | CREATE | APPEND
    logStream.init(file, 0x02 | 0x08 | 0x10, 0o644, 0);
  } catch (e) {
    logStream = null;
  }
}

function log(text, level = "info") {
  const line = `${new Date().toISOString()} [${level}] ${text}`;
  try {
    dump(`mix-gecko | ${line}\n`);
  } catch (e) {
    // no console is attached
  }
  if (logStream) {
    try {
      logStream.write(`${line}\n`, line.length + 1);
    } catch (e) {
      // the log file went away
    }
  }
  emit({ type: "log", level, text });
}

// Events are held until the channel is open, so nothing that happens during startup is lost.
function emit(payload) {
  if (channelOpen) {
    bridge.event(payload);
  } else {
    queued.push(payload);
  }
}

const bridge = {
  cursor: 0,
  failures: 0,
  stopped: false,
  queue: Promise.resolve(),

  // Events are posted one after the other, so Mix sees them in the order they happened.
  event(payload) {
    this.queue = this.queue.then(() => this.post(payload)).catch(() => {});
    return this.queue;
  },

  async post(payload) {
    await fetch(`${config.url}/event`, {
      method: "POST",
      headers: {
        Authorization: `Bearer ${config.token}`,
        "Content-Type": "application/json",
      },
      body: JSON.stringify(payload),
    });
  },

  async run() {
    while (!this.stopped) {
      try {
        const response = await fetch(`${config.url}/next?after=${this.cursor}`, {
          headers: { Authorization: `Bearer ${config.token}` },
          signal: AbortSignal.timeout(POLL_TIMEOUT_MS),
        });
        if (!response.ok) {
          throw new Error(`HTTP ${response.status}`);
        }
        const payload = await response.json();
        this.failures = 0;
        if (typeof payload.seq === "number") {
          this.cursor = payload.seq;
        }
        for (const command of payload.commands || []) {
          try {
            await handleCommand(command);
          } catch (e) {
            log(`command ${command && command.type} failed: ${e}`, "error");
          }
        }
      } catch (e) {
        this.failures++;
        log(`command channel failed (${this.failures}): ${e}`, "warn");
        if (this.failures >= MAX_CHANNEL_FAILURES) {
          quit("Mix is not answering");
          return;
        }
        await sleep(500);
      }
    }
  },
};

async function handleCommand(command) {
  switch (command.type) {
    case "open-tab":
      openTabFromMix(command);
      break;
    case "close-tab":
      closeTabFromMix(command);
      break;
    case "select-tab":
      selectTabFromMix(command);
      break;
    case "order-tabs":
      applyHostOrder(command.tabs);
      break;
    case "navigate": {
      const tab = activeOrWarn(command.type);
      if (tab) {
        navigate(tab, command.url);
      }
      break;
    }
    case "go-back": {
      const tab = activeOrWarn(command.type);
      if (tab) {
        tab.browser.goBack();
      }
      break;
    }
    case "go-forward": {
      const tab = activeOrWarn(command.type);
      if (tab) {
        tab.browser.goForward();
      }
      break;
    }
    case "reload": {
      const tab = activeOrWarn(command.type);
      if (tab) {
        tab.browser.reload();
      }
      break;
    }
    case "stop": {
      const tab = activeOrWarn(command.type);
      if (tab) {
        tab.browser.stop();
      }
      break;
    }
    case "install-extension":
      await installExtension(command.path);
      break;
    case "set-zoom": {
      const tab = activeOrWarn(command.type);
      if (tab) {
        setZoom(tab, command.level);
      }
      break;
    }
    case "find": {
      const tab = activeOrWarn(command.type);
      if (tab) {
        findInPage(tab, command.text, command.backward, command.restart);
      }
      break;
    }
    case "print": {
      const tab = activeOrWarn(command.type);
      if (tab) {
        await printPage(tab);
      }
      break;
    }
    case "set-muted": {
      const tab = activeOrWarn(command.type);
      if (tab) {
        setMuted(tab, !!command.muted);
      }
      break;
    }
    case "screenshot": {
      const tab = activeOrWarn(command.type);
      if (tab) {
        await screenshot(tab, !!command.full);
      }
      break;
    }
    case "bind-shortcuts":
      bindShortcuts(command.combos);
      break;
    case "download-to":
      saveDownload(command.id, command.path);
      break;
    case "download-cancel":
      cancelDownload(command.id);
      break;
    case "permission-answer":
      answerPermission(command.id, !!command.allow);
      break;
    case "exit-fullscreen":
      leavePageFullscreen();
      break;
    case "report":
      reportDiagnostics();
      break;
    case "quit":
      quit("Mix asked the host to quit");
      break;
    default:
      log(`unknown command ${command.type}`, "warn");
  }
}

function activeOrWarn(commandType) {
  if (activeTab) {
    return activeTab;
  }
  log(`command ${commandType} has no tab on screen`, "warn");
  return null;
}

// ---------------------------------------------------------------------------------------
// Tabs
// ---------------------------------------------------------------------------------------

function dispatchTabEvent(tab, type, detail) {
  try {
    const event = new CustomEvent(type, { bubbles: true, detail: detail || {} });
    tab.nativeTab.dispatchEvent(event);
  } catch (e) {
    log(`tab event ${type} failed: ${e}`, "warn");
  }
}

// A <tab> is a real element in a hidden <tabs> container: extension code expects a native
// tab to be an event target whose events bubble up to the window, to have a parent node
// while it exists and to carry the fields tabbrowser puts on it. The fields are own
// properties of the element, defined once below.
function decorateNativeTab(tab) {
  const el = tab.nativeTab;
  const field = (name, initial) => {
    let value = initial;
    Object.defineProperty(el, name, {
      configurable: true,
      get: () => value,
      set: next => {
        value = next;
      },
    });
  };
  field("linkedBrowser", tab.browser);
  field("browser", tab.browser);
  field("linkedPanel", tab.browser);
  field("documentGlobal", window);
  field("_tPos", 0);
  field("soundPlaying", false);
  field("muted", false);
  field("muteReason", null);
  field("lastAccessed", Date.now());
  field("pinned", false);
  field("multiselected", false);
  field("successor", null);
  field("group", null);
  field("splitview", null);
  field("hidden", false);
  field("selected", false);
  field("closing", false);
  field("undiscardable", false);
  field("openerTab", null);
  field("image", "");
  field("label", "");
  el.toggleMuteAudio = reason => {
    const muted = !el.muted;
    try {
      if (muted) {
        tab.browser.mute();
      } else {
        tab.browser.unmute();
      }
    } catch (e) {
      log(`cannot change mute: ${e}`, "error");
    }
    el.muted = muted;
    el.muteReason = muted ? reason || null : null;
    reportAudio(tab);
  };
}

function reindexTabs() {
  if (!tabsEl) {
    return;
  }
  const tabs = tabsEl.children;
  for (let index = 0; index < tabs.length; index++) {
    tabs[index]._tPos = index;
  }
}

function setActiveFlag(browser, on) {
  try {
    const bc = browser.browsingContext;
    if (bc) {
      bc.isActive = on;
    }
  } catch (e) {
    // the browser has no browsing context yet
  }
}

function createHostTab(id, url, options = {}) {
  const key = String(id);
  const browser = document.createXULElement("browser");
  browser.setAttribute("remote", "true");
  browser.setAttribute("remoteType", "extension");
  browser.setAttribute("type", "content");
  browser.setAttribute("messagemanagergroup", "browsers");
  browser.setAttribute("flex", "1");
  browser.style.display = "none";
  viewsEl.appendChild(browser);

  const nativeTab = document.createXULElement("tab");
  tabsEl.appendChild(nativeTab);

  const tab = {
    id: key,
    browser,
    nativeTab,
    loading: false,
    audioPlaying: false,
    findReady: false,
    pendingVisit: null,
    iconURL: "",
  };
  tabByNative.set(nativeTab, tab);
  decorateNativeTab(tab);
  hostTabs.set(key, tab);

  const number = Number(key);
  if (Number.isFinite(number) && Math.floor(number) === number && number >= nextTabNumber) {
    nextTabNumber = Math.floor(number) + 1;
  }
  reindexTabs();
  watchTab(tab);
  for (const listener of tabProgressListeners) {
    attachProgressListener(tab, listener);
  }
  dispatchTabEvent(tab, "TabOpen", { adoptedTab: null });
  if (options.emitOpened) {
    emit({ type: "tab-opened", tab: key, url: url || "" });
  }
  if (url) {
    // Loading in a microtask lets `tabTracker.addTabReadyBlocker`, called right after
    // `gBrowser.addTab` returns, see the tab before the page commits.
    Promise.resolve().then(() => {
      if (hostTabs.get(key) === tab) {
        navigate(tab, url);
      }
    });
  }
  if (options.active) {
    selectHostTab(tab);
  }
  return tab;
}

function selectHostTab(tab, options = {}) {
  if (!tab || hostTabs.get(tab.id) !== tab || activeTab === tab) {
    return;
  }
  const previous = activeTab;
  if (previous) {
    if (fullscreenActive && fullscreenTabId === previous.id) {
      // Firefox leaves fullscreen when the tab changes; so does the host.
      leavePageFullscreen();
    }
    previous.browser.style.display = "none";
    setActiveFlag(previous.browser, false);
    previous.nativeTab.selected = false;
  }
  activeTab = tab;
  tab.browser.style.display = "";
  setActiveFlag(tab.browser, true);
  tab.nativeTab.selected = true;
  tab.nativeTab.lastAccessed = Date.now();
  dispatchTabEvent(tab, "TabSelect", {
    previousTab: previous ? previous.nativeTab : undefined,
  });
  if (options.notifyMix !== false) {
    emit({ type: "tab-selected", tab: tab.id });
  }
}

function detachProgressListeners(tab) {
  for (const [listener, perBrowser] of progressAdapters) {
    const adapter = perBrowser.get(tab.browser);
    if (adapter) {
      try {
        tab.browser.removeProgressListener(adapter);
      } catch (e) {
        // the browser is already gone
      }
      perBrowser.delete(tab.browser);
      if (perBrowser.size === 0) {
        progressAdapters.delete(listener);
      }
    }
  }
}

function removeHostTab(tab, options = {}) {
  if (!tab || hostTabs.get(tab.id) !== tab) {
    return;
  }
  const wasActive = activeTab === tab;
  const index = Array.prototype.indexOf.call(tabsEl.children, tab.nativeTab);
  if (fullscreenActive && fullscreenTabId === tab.id) {
    leavePageFullscreen();
  }
  dispatchTabEvent(tab, "TabClose", { adoptedBy: null });
  detachProgressListeners(tab);
  hostTabs.delete(tab.id);
  if (activeTab === tab) {
    activeTab = null;
  }
  try {
    tab.browser.remove();
  } catch (e) {
    // already removed
  }
  try {
    tab.nativeTab.remove();
  } catch (e) {
    // already removed
  }
  reindexTabs();
  if (options.notifyMix !== false) {
    emit({ type: "tab-closed", tab: tab.id });
  }
  if (wasActive) {
    const remaining = tabsEl.children;
    if (remaining.length) {
      const at = Math.max(0, Math.min(index, remaining.length - 1));
      const next = tabByNative.get(remaining[at]);
      if (next) {
        // Mix decides which of its tabs follows a close it is told about and sends
        // `select-tab`; picking one here only keeps extensions seeing an active tab.
        // Telling Mix would override its choice - a webview tab on screen, or a
        // close-to setting that picks another Gecko tab.
        selectHostTab(next, { notifyMix: false });
      }
    }
  }
}

// An extension asked for a tab: it was created through the gBrowser stand-in and already
// announced itself with `tab-opened`; Mix adds the row of the strip for it.
function openNewHostTab(url) {
  const id = String(nextTabNumber++);
  return createHostTab(id, url, { emitOpened: true, active: true });
}

function openTabFromMix(command) {
  const id = String(command.tab || "");
  if (!id) {
    return;
  }
  const existing = hostTabs.get(id);
  if (existing) {
    if (command.url) {
      navigate(existing, command.url);
    }
    if (command.active) {
      selectHostTab(existing);
    }
    return;
  }
  createHostTab(id, command.url || "", { active: !!command.active });
}

function closeTabFromMix(command) {
  const tab = hostTabs.get(String(command.tab || ""));
  if (!tab) {
    log(`close-tab: no tab ${command.tab}`, "warn");
    return;
  }
  // Mix chose which tab follows, so the one picked here silently is replaced by the
  // `select-tab` Mix sends next; nothing is reported back.
  removeHostTab(tab, { notifyMix: false });
}

function selectTabFromMix(command) {
  const tab = hostTabs.get(String(command.tab || ""));
  if (!tab) {
    log(`select-tab: no tab ${command.tab}`, "warn");
    return;
  }
  selectHostTab(tab);
}

function tabForBrowserElement(browser) {
  for (const tab of hostTabs.values()) {
    if (tab.browser === browser) {
      return tab;
    }
  }
  return null;
}

// ---------------------------------------------------------------------------------------
// The page
// ---------------------------------------------------------------------------------------

function reportState(tab) {
  let url = "";
  let title = "";
  let canGoBack = false;
  let canGoForward = false;
  try {
    url = tab.browser.currentURI ? tab.browser.currentURI.spec : "";
    title = tab.browser.contentTitle || "";
    canGoBack = !!tab.browser.canGoBack;
    canGoForward = !!tab.browser.canGoForward;
  } catch (e) {
    // the browser is not ready yet
  }
  if (tab.loading) {
    tab.nativeTab.setAttribute("busy", "true");
  } else {
    tab.nativeTab.removeAttribute("busy");
  }
  if (title) {
    tab.nativeTab.label = title;
  }
  emit({
    type: "state",
    tab: tab.id,
    url,
    title,
    loading: tab.loading,
    canGoBack,
    canGoForward,
  });
}

function watchTab(tab) {
  const browser = tab.browser;
  const { STATE_START, STATE_STOP, STATE_IS_NETWORK } = Ci.nsIWebProgressListener;
  const listener = {
    QueryInterface: ChromeUtils.generateQI([
      "nsIWebProgressListener",
      "nsISupportsWeakReference",
    ]),
    onLocationChange(webProgress) {
      if (webProgress.isTopLevel) {
        reportState(tab);
      }
    },
    onStateChange(webProgress, request, stateFlags) {
      if (!webProgress.isTopLevel || !(stateFlags & STATE_IS_NETWORK)) {
        return;
      }
      if (stateFlags & STATE_START) {
        tab.loading = true;
      } else if (stateFlags & STATE_STOP) {
        tab.loading = false;
      } else {
        return;
      }
      reportState(tab);
      if (!tab.loading) {
        notePageStopped(tab);
      }
    },
    onProgressChange() {},
    onStatusChange() {},
    onSecurityChange() {},
    onContentBlockingEvent() {},
    onRefreshAttempted() {},
  };
  browser.addProgressListener(listener, Ci.nsIWebProgress.NOTIFY_ALL);
  // The page is in another process, and its title reaches the element as `pagetitlechanged`,
  // which is what Firefox's own tab strip listens for. `DOMTitleChanged` is the event of a
  // document in this process and never comes here: a title the page sets after it has loaded
  // - from its own script, from a content script, from a single page app - used to go
  // unnoticed, and the tab kept the title the page had when it finished loading.
  browser.addEventListener("pagetitlechanged", () => {
    reportState(tab);
    noteTitleChanged(tab);
  });
  try {
    browser.addEventListener("DOMAudioPlaybackStarted", () => {
      tab.audioPlaying = true;
      reportAudio(tab);
    });
    browser.addEventListener("DOMAudioPlaybackStopped", () => {
      tab.audioPlaying = false;
      reportAudio(tab);
    });
  } catch (e) {
    log(`audio state is not available: ${e}`, "warn");
  }
  installFinder(tab);
}

// ---------------------------------------------------------------------------------------
// The extensions' history
// ---------------------------------------------------------------------------------------

// The page runs in another process. Firefox turns on the docShell history integration
// (browsingContext.useGlobalHistory), which is what records visits in Places, only for a
// local browser (browser-custom-element.mjs), so nothing records what the view loads: an
// extension's history.search and onVisited would only see pages the extension adds itself.
// Every finished top-level http(s) load is written to Places here instead. The title is
// taken when the load finishes; a page that sets its title afterwards is written when the
// title shows up, waiting at most a few seconds for it.
const HISTORY_TITLE_WAIT_MS = 3000;
let historyWrites = Promise.resolve();

function queueVisit(url, title) {
  historyWrites = historyWrites.then(async () => {
    try {
      const { History } = ChromeUtils.importESModule(
        "resource://gre/modules/History.sys.mjs"
      );
      await History.insert({
        url,
        title,
        visits: [
          { date: new Date(), transition: Ci.nsINavHistoryService.TRANSITION_LINK },
        ],
      });
    } catch (e) {
      log(`history visit not recorded for ${url}: ${e}`, "warn");
    }
  });
}

function settlePendingVisit(tab, title) {
  if (!tab.pendingVisit) {
    return;
  }
  const visit = tab.pendingVisit;
  tab.pendingVisit = null;
  clearTimeout(visit.timer);
  queueVisit(visit.url, title || "");
}

function notePageStopped(tab) {
  let url = "";
  let title = "";
  try {
    url = tab.browser.currentURI ? tab.browser.currentURI.spec : "";
    title = tab.browser.contentTitle || "";
  } catch (e) {
    return;
  }
  // A page still waiting for its title has been left behind by this load.
  if (tab.pendingVisit && tab.pendingVisit.url !== url) {
    settlePendingVisit(tab, "");
  }
  if (!/^https?:/i.test(url) || tab.pendingVisit) {
    return;
  }
  if (title) {
    queueVisit(url, title);
    return;
  }
  tab.pendingVisit = { url, timer: 0 };
  tab.pendingVisit.timer = setTimeout(() => {
    if (tab.pendingVisit && tab.pendingVisit.url === url) {
      let late = "";
      try {
        late = tab.browser.contentTitle || "";
      } catch (e) {
        // the page is gone
      }
      settlePendingVisit(tab, late);
    }
  }, HISTORY_TITLE_WAIT_MS);
}

function noteTitleChanged(tab) {
  if (!tab.pendingVisit) {
    return;
  }
  let title = "";
  try {
    title = tab.browser.contentTitle || "";
  } catch (e) {
    return;
  }
  if (title) {
    settlePendingVisit(tab, title);
  }
}

function navigate(tab, url) {
  if (!url) {
    return;
  }
  try {
    tab.browser.loadURI(Services.io.newURI(url), {
      triggeringPrincipal: Services.scriptSecurityManager.getSystemPrincipal(),
    });
  } catch (e) {
    log(`cannot load ${url}: ${e}`, "error");
  }
}

function setZoom(tab, level) {
  const value = Number(level);
  if (!Number.isFinite(value) || value <= 0) {
    return;
  }
  try {
    tab.browser.fullZoom = value;
  } catch (e) {
    log(`cannot zoom to ${level}: ${e}`, "error");
  }
}

// The page's own finder, the one Firefox's find bar drives: it runs in the content process
// and reports each match back as a find result. A fresh query starts at the top of the page;
// a repeat steps from the match on screen.
function installFinder(tab) {
  try {
    tab.browser.finder.addResultListener({
      onFindResult(data) {
        emit({
          type: "find-result",
          tab: tab.id,
          found: data.result !== Ci.nsITypeAheadFind.FIND_NOTFOUND,
        });
      },
    });
    tab.findReady = true;
  } catch (e) {
    log(`find is not available: ${e}`, "warn");
  }
}

function findInPage(tab, text, backward, restart) {
  if (!tab.findReady || typeof text !== "string" || text.length === 0) {
    return;
  }
  try {
    if (restart) {
      tab.browser.finder.fastFind(text, false, true);
    } else {
      tab.browser.finder.findAgain(text, !!backward, false, true);
    }
  } catch (e) {
    log(`cannot search the page: ${e}`, "error");
    emit({ type: "find-result", tab: tab.id, found: false });
  }
}

// Prints the page on screen the way the rest of the app does: the system print dialog, then
// the job goes to the runtime's print engine. Firefox's own print UI (PrintUtils) needs the
// tab-modal dialog box of a tabbrowser, which this window does not have; the dialog service
// and BrowsingContext.print are all it takes to print without it.
async function printPage(tab) {
  try {
    const settings = Cc["@mozilla.org/gfx/printsettings-service;1"].getService(
      Ci.nsIPrintSettingsService
    );
    let printer = settings.lastUsedPrinterName;
    if (!printer) {
      printer = Cc["@mozilla.org/gfx/printerlist;1"].getService(Ci.nsIPrinterList)
        .systemDefaultPrinterName;
    }
    const printSettings = settings.createNewPrintSettings();
    printSettings.printerName = printer;
    if (printer) {
      try {
        settings.initPrintSettingsFromPrinter(printer, printSettings);
      } catch (e) {
        // a printer that cannot be queried still prints with the defaults
      }
    }
    try {
      settings.initPrintSettingsFromPrefs(
        printSettings,
        true,
        printSettings.kInitSaveAll
      );
    } catch (e) {
      log(`print settings from prefs failed: ${e}`, "warn");
    }
    const dialog = Cc["@mozilla.org/widget/printdialog-service;1"].getService(
      Ci.nsIPrintDialogService
    );
    await dialog.showPrintDialog(window, false, printSettings);
    settings.maybeSaveLastUsedPrinterNameToPrefs(printSettings.printerName);
    settings.maybeSavePrintSettingsToPrefs(
      printSettings,
      Ci.nsIPrintSettings.kPrintDialogPersistSettings
    );
    await tab.browser.browsingContext.print(printSettings);
    log("page sent to the printer");
  } catch (e) {
    if (e.result === Cr.NS_ERROR_ABORT) {
      log("print cancelled");
    } else {
      log(`cannot print: ${e}`, "error");
    }
  }
}

// The page's own audio: the browser element announces when sound starts and stops, and
// knows whether it is muted. Both are reported so the strip's speaker and mute button show
// what is really happening, and `set-muted` moves the runtime's mute along with them.
function reportAudio(tab) {
  let muted = false;
  try {
    muted = !!tab.browser.audioMuted;
  } catch (e) {
    // no audio state to report yet
  }
  tab.nativeTab.soundPlaying = !!tab.audioPlaying;
  tab.nativeTab.muted = muted;
  emit({ type: "audio", tab: tab.id, playing: !!tab.audioPlaying, muted });
}

function setMuted(tab, muted) {
  try {
    if (muted) {
      tab.browser.mute();
    } else {
      tab.browser.unmute();
    }
  } catch (e) {
    log(`cannot change mute: ${e}`, "error");
  }
  reportAudio(tab);
}

// Captures the page as a png in the host's profile, the way the app's screenshot command
// captures a webview tab. The page is rendered by the runtime itself (drawSnapshot); a full
// page is measured in the content process and drawn in vertical strips so no single
// snapshot becomes too large.
const SCREENSHOT_CHUNK = 4000;
const SCREENSHOT_MAX_WIDTH = 20000;
const SCREENSHOT_MAX_HEIGHT = 20000;

async function pageDimensions(wgp) {
  const actor = wgp.getActor("MixPageInfo");
  if (!actor) {
    throw new Error("the runtime cannot measure the page");
  }
  const size = await actor.sendQuery("dimensions");
  if (!size || !(size.width > 0) || !(size.height > 0)) {
    throw new Error("the page has no size");
  }
  return {
    width: Math.min(Math.ceil(size.width), SCREENSHOT_MAX_WIDTH),
    height: Math.min(Math.ceil(size.height), SCREENSHOT_MAX_HEIGHT),
  };
}

async function screenshot(tab, full) {
  try {
    const browser = tab.browser;
    const bc = browser.browsingContext;
    const wgp = bc && bc.currentWindowGlobal;
    if (!wgp || typeof wgp.drawSnapshot !== "function") {
      throw new Error("the runtime cannot capture the page");
    }
    const dpr = window.devicePixelRatio || 1;
    const zoom = browser.fullZoom || 1;
    const background = "rgb(255, 255, 255)";
    let page = null;
    if (full) {
      try {
        page = await pageDimensions(wgp);
      } catch (e) {
        log(`cannot measure the page: ${e}`, "warn");
      }
    }
    let canvas;
    if (page) {
      const scale = dpr * zoom;
      canvas = new OffscreenCanvas(
        Math.ceil(page.width * scale),
        Math.ceil(page.height * scale)
      );
      const context = canvas.getContext("2d");
      context.fillStyle = background;
      context.fillRect(0, 0, canvas.width, canvas.height);
      for (let top = 0; top < page.height; top += SCREENSHOT_CHUNK) {
        const strip = Math.min(SCREENSHOT_CHUNK, page.height - top);
        const rect = new DOMRect(0, top, page.width, strip);
        const image = await wgp.drawSnapshot(rect, scale, background);
        if (!image) {
          throw new Error("the page did not render");
        }
        context.drawImage(image, 0, Math.round(top * scale));
        if (typeof image.close === "function") {
          image.close();
        }
      }
    } else {
      const image = await wgp.drawSnapshot(null, dpr * zoom, background);
      if (!image) {
        throw new Error("the page did not render");
      }
      canvas = new OffscreenCanvas(image.width, image.height);
      canvas.getContext("2d").drawImage(image, 0, 0);
      if (typeof image.close === "function") {
        image.close();
      }
    }
    const blob = await canvas.convertToBlob({ type: "image/png" });
    const dir = PathUtils.join(PathUtils.profileDir, "screenshots");
    await IOUtils.makeDirectory(dir, { ignoreExisting: true, createAncestors: true });
    const path = PathUtils.join(dir, `shot-${Date.now()}.png`);
    await IOUtils.write(path, new Uint8Array(await blob.arrayBuffer()));
    emit({ type: "screenshot", tab: tab.id, path });
    log(`captured the page into ${path}`);
  } catch (e) {
    log(`cannot capture the page: ${e}`, "error");
    emit({ type: "screenshot-failed", tab: tab.id, error: String(e) });
  }
}

// A page that opens a window of its own (a target=_blank link, window.open) comes through
// the window's browserDOMWindow. A Gecko page stays in the Gecko view: the address opens
// in a new tab of the host, which Mix shows in its strip. A refusal is an error rather
// than a null answer, because a null answer lets the window watcher fall back to opening a
// blank window of the runtime's own.
function installBrowserDOMWindow() {
  const refuse = () => {
    throw Components.Exception("opened by Mix", Cr.NS_ERROR_ABORT);
  };
  const openFromPage = (uri, where) => {
    try {
      const spec = uri ? uri.spec : "";
      if (where === Ci.nsIBrowserDOMWindow.OPEN_CURRENTWINDOW) {
        if (spec && activeTab) {
          navigate(activeTab, spec);
        }
        return activeTab ? activeTab.browser.browsingContext : refuse();
      }
      if (spec && /^https?:/i.test(spec)) {
        openNewHostTab(spec);
      } else if (spec) {
        log(`ignoring a popup for ${spec}`, "warn");
      }
    } catch (e) {
      log(`popup failed: ${e}`, "error");
    }
    return refuse();
  };
  window.browserDOMWindow = {
    QueryInterface: ChromeUtils.generateQI(["nsIBrowserDOMWindow"]),
    openURI(uri, openWindowInfo, where) {
      return openFromPage(uri, where);
    },
    createContentWindow(uri, openWindowInfo, where) {
      return openFromPage(uri, where);
    },
    openURIInFrame(uri, params, where) {
      return openFromPage(uri, where);
    },
    createContentWindowInFrame(uri, params, where) {
      return openFromPage(uri, where);
    },
    canClose() {
      return true;
    },
    get tabCount() {
      return hostTabs.size;
    },
  };
}

// ---------------------------------------------------------------------------------------
// Downloads
// ---------------------------------------------------------------------------------------

// A page download reaches the runtime's helper-app dialog. The host hands the request to
// Mix, which picks the file name and the folder the same way it does for a webview tab;
// the runtime's own transfer is cancelled so the file is not written twice. The one
// exception is a url the internal engine cannot fetch - a blob: or data: document the page
// made - which the runtime itself writes to the path Mix names.
const pendingDownloads = new Map();
const hostDownloads = new Map();
let nextDownloadId = 1;

function registerDownloadHandler() {
  try {
    const registrar = Components.manager.QueryInterface(Ci.nsIComponentRegistrar);
    const cid = Services.uuid.generateUUID();
    const factory = {
      createInstance(iid) {
        const dialog = {
          show(aLauncher) {
            beginDownload(aLauncher);
          },
          promptForSaveToFileAsync(aLauncher, aContext, aDefaultFileName) {
            beginDownload(aLauncher, aDefaultFileName);
          },
          QueryInterface: ChromeUtils.generateQI(["nsIHelperAppLauncherDialog"]),
        };
        return dialog.QueryInterface(iid);
      },
      QueryInterface: ChromeUtils.generateQI(["nsIFactory"]),
    };
    registrar.registerFactory(
      cid,
      "Mix download dialog",
      "@mozilla.org/helperapplauncherdialog;1",
      factory
    );
  } catch (e) {
    log(`download handler is not available: ${e}`, "warn");
  }
}

function beginDownload(launcher, defaultName) {
  let url = "";
  try {
    url = launcher.source ? launcher.source.spec : "";
  } catch (e) {
    // a launcher without a source has nothing to name the download by
  }
  let name = typeof defaultName === "string" ? defaultName : "";
  if (!name) {
    try {
      name = launcher.suggestedFileName || "";
    } catch (e) {
      name = "";
    }
  }
  const id = nextDownloadId++;
  const tab = activeTab ? activeTab.id : "";
  pendingDownloads.set(id, { launcher, url, name, tab, target: "" });
  emit({ type: "download", tab, id, url, name });
}

// Windows paths compare without case; the runtime may spell a separator either way.
function pathKey(path) {
  return String(path).replace(/\//g, "\\").toLowerCase();
}

function saveDownload(id, path) {
  const entry = pendingDownloads.get(id);
  if (!entry) {
    return;
  }
  try {
    const file = Cc["@mozilla.org/file/local;1"].createInstance(Ci.nsIFile);
    file.initWithPath(path);
    entry.target = path;
    hostDownloads.set(pathKey(path), id);
    entry.launcher.saveDestinationAvailable(file);
    log(`download ${id} saved by the runtime to ${path}`);
  } catch (e) {
    pendingDownloads.delete(id);
    emit({ type: "download-failed", id, error: String(e) });
  }
}

function cancelDownload(id) {
  const entry = pendingDownloads.get(id);
  pendingDownloads.delete(id);
  if (!entry) {
    return;
  }
  if (entry.target) {
    hostDownloads.delete(pathKey(entry.target));
  }
  try {
    entry.launcher.cancel(Cr.NS_BINDING_ABORTED);
  } catch (e) {
    log(`download ${id} could not be cancelled: ${e}`, "warn");
  }
}

// A download the runtime writes itself is announced through the runtime's downloads list;
// the target path ties it back to the request Mix named the file for.
async function watchHostDownloads() {
  try {
    const { Downloads } = ChromeUtils.importESModule("resource://gre/modules/Downloads.sys.mjs");
    const list = await Downloads.getList(Downloads.ALL);
    await list.addView({
      onDownloadAdded(download) {
        reportHostDownload(download);
      },
      onDownloadChanged(download) {
        reportHostDownload(download);
      },
      onDownloadRemoved() {},
    });
  } catch (e) {
    log(`download watcher is not available: ${e}`, "warn");
  }
}

function reportHostDownload(download) {
  let path = "";
  try {
    path = download.target ? download.target.path : "";
  } catch (e) {
    return;
  }
  if (!path) {
    return;
  }
  const key = pathKey(path);
  const id = hostDownloads.get(key);
  if (id === undefined) {
    return;
  }
  if (download.succeeded) {
    hostDownloads.delete(key);
    pendingDownloads.delete(id);
    emit({ type: "download-done", id });
  } else if (download.error || download.canceled) {
    hostDownloads.delete(key);
    pendingDownloads.delete(id);
    emit({ type: "download-failed", id, error: String(download.error || "canceled") });
  }
}

// ---------------------------------------------------------------------------------------
// Permissions
// ---------------------------------------------------------------------------------------

// Firefox asks for geolocation and notifications through the content permission prompt.
// The host hands the question to Mix, which decides from what it remembers and otherwise
// shows the same overlay a webview tab gets; the answer comes back as a command.
const PERMISSION_KINDS = {
  geolocation: "geolocation",
  "desktop-notification": "notifications",
  camera: "camera",
  microphone: "microphone",
};
const pendingPermits = new Map();
let nextPermitId = 1;

function registerPermissionPrompt() {
  try {
    const registrar = Components.manager.QueryInterface(Ci.nsIComponentRegistrar);
    const cid = Services.uuid.generateUUID();
    const factory = {
      createInstance(iid) {
        const prompt = {
          prompt(request) {
            beginPermission(request);
          },
          QueryInterface: ChromeUtils.generateQI(["nsIContentPermissionPrompt"]),
        };
        return prompt.QueryInterface(iid);
      },
      QueryInterface: ChromeUtils.generateQI(["nsIFactory"]),
    };
    registrar.registerFactory(
      cid,
      "Mix permission prompt",
      "@mozilla.org/content-permission/prompt;1",
      factory
    );
  } catch (e) {
    log(`permission prompt is not available: ${e}`, "warn");
  }
}

function beginPermission(request) {
  const types = [];
  try {
    const list = request.types.QueryInterface(Ci.nsIArray);
    for (let i = 0; i < list.length; i++) {
      types.push(list.queryElementAt(i, Ci.nsIContentPermissionType).type);
    }
  } catch (e) {
    log(`cannot read a permission request: ${e}`, "warn");
    request.cancel();
    return;
  }
  // Mix's prompt names one kind for one origin: a request bundling several kinds is
  // refused rather than shown with only its first kind answered.
  if (types.length !== 1 || !Object.hasOwn(PERMISSION_KINDS, types[0])) {
    log(`unsupported permission request: ${types.join(", ") || "none"}`, "warn");
    request.cancel();
    return;
  }
  let origin = "";
  try {
    origin = request.principal ? request.principal.origin : "";
  } catch (e) {
    origin = "";
  }
  if (!/^https?:\/\//i.test(origin)) {
    log(`permission request from an origin Mix cannot prompt for: ${origin || "(none)"}`, "warn");
    request.cancel();
    return;
  }
  const kind = PERMISSION_KINDS[types[0]];
  const id = nextPermitId++;
  const tab = activeTab ? activeTab.id : "";
  pendingPermits.set(id, { request, origin, kind, tab });
  emit({ type: "permission-request", tab, id, origin, kind });
}

function answerPermission(id, allow) {
  const entry = pendingPermits.get(id);
  if (!entry) {
    return;
  }
  pendingPermits.delete(id);
  try {
    if (allow) {
      entry.request.allow();
    } else {
      entry.request.cancel();
    }
  } catch (e) {
    log(`permission ${id} could not be answered: ${e}`, "warn");
  }
}

// ---------------------------------------------------------------------------------------
// Fullscreen
// ---------------------------------------------------------------------------------------

// None of the host's browsers belongs to Firefox's tabbrowser, so a page's requestFullscreen
// is carried by the MixFullscreen actor pair: the parent turns it into the runtime's
// remote-frame fullscreen state, the window's own fullscreen events tell the content
// document to enter or leave, and Mix is told which tab so it can hide its strip and give
// the page the whole window.
let fullscreenActive = false;
let fullscreenTabId = "";

function fullscreenActor(tab) {
  const bc = tab && tab.browser.browsingContext;
  const global = bc && bc.currentWindowGlobal;
  if (!global || typeof global.getActor !== "function") {
    return null;
  }
  return global.getActor("MixFullscreen");
}

function watchFullscreen() {
  window.addEventListener(
    "MozDOMFullscreen:Entered",
    event => {
      const tab = tabForBrowserElement(event.target);
      if (!tab) {
        return;
      }
      const actor = fullscreenActor(tab);
      if (!actor) {
        document.exitFullscreen().catch(() => {});
        return;
      }
      actor.sendAsyncMessage("MixFullscreen:Entered", {});
      if (!fullscreenActive) {
        fullscreenActive = true;
        fullscreenTabId = tab.id;
        emit({ type: "fullscreen", tab: tab.id, on: true });
      }
    },
    true
  );
  window.addEventListener(
    "MozDOMFullscreen:Exited",
    () => {
      if (!fullscreenActive) {
        return;
      }
      const id = fullscreenTabId;
      fullscreenActive = false;
      fullscreenTabId = "";
      const tab = hostTabs.get(id);
      const actor = tab ? fullscreenActor(tab) : null;
      if (actor) {
        actor.sendAsyncMessage("MixFullscreen:Exited", {});
      }
      emit({ type: "fullscreen", tab: id, on: false });
    },
    true
  );
}

function leavePageFullscreen() {
  if (!fullscreenActive) {
    return;
  }
  try {
    document.exitFullscreen().catch(e => log(`cannot leave fullscreen: ${e}`, "warn"));
  } catch (e) {
    log(`cannot leave fullscreen: ${e}`, "warn");
  }
}

// The whole page is inside the host window and that window has no injected script, so the
// combinations a reader bound are installed here as XUL keys. Firefox's own shortcuts work
// the same way while a page has focus: the key is matched in the chrome process and its
// command fires, and the combination is reported to Mix, which resolves what it does.
const KEYCODES = {
  space: "VK_SPACE",
  escape: "VK_ESCAPE",
  enter: "VK_RETURN",
  tab: "VK_TAB",
  backspace: "VK_BACK",
  delete: "VK_DELETE",
  insert: "VK_INSERT",
  home: "VK_HOME",
  end: "VK_END",
  pageup: "VK_PAGE_UP",
  pagedown: "VK_PAGE_DOWN",
  up: "VK_UP",
  down: "VK_DOWN",
  left: "VK_LEFT",
  right: "VK_RIGHT",
};

function keyElementsFor(combo) {
  const parts = String(combo).split("+");
  const name = parts.pop();
  const modifiers = [];
  for (const part of parts) {
    if (part === "ctrl") modifiers.push("control");
    else if (part === "alt") modifiers.push("alt");
    else if (part === "shift") modifiers.push("shift");
    else if (part === "meta") modifiers.push("meta");
  }
  const mods = modifiers.join(",");
  const out = [];
  if (Object.hasOwn(KEYCODES, name)) {
    out.push({ keycode: KEYCODES[name], modifiers: mods });
  } else if (/^f([1-9]|1[0-2])$/.test(name)) {
    out.push({ keycode: "VK_" + name.toUpperCase(), modifiers: mods });
  } else if (name.length === 1) {
    const shifted = modifiers.includes("shift") && /[a-z]/.test(name);
    out.push({ key: shifted ? name.toUpperCase() : name, modifiers: mods });
    // Ctrl+Shift+= arrives as "+" and means the same as Ctrl+=, the way the injected script
    // spells it.
    if (name === "=") {
      const plusMods = modifiers.includes("shift") ? modifiers : modifiers.concat("shift");
      out.push({ key: "+", modifiers: plusMods.join(",") });
    }
  }
  return out;
}

function bindShortcuts(combos) {
  const existing = document.getElementById("mix-keyset");
  if (existing) {
    existing.remove();
  }
  if (!Array.isArray(combos) || combos.length === 0) {
    return;
  }
  try {
    const keyset = document.createXULElement("keyset");
    keyset.id = "mix-keyset";
    let count = 0;
    for (const combo of combos) {
      if (typeof combo !== "string") {
        continue;
      }
      for (const attrs of keyElementsFor(combo)) {
        const key = document.createXULElement("key");
        for (const [attr, value] of Object.entries(attrs)) {
          if (value) {
            key.setAttribute(attr, value);
          }
        }
        key.addEventListener("command", () => emit({ type: "shortcut", combo }));
        keyset.appendChild(key);
        count++;
      }
    }
    document.documentElement.appendChild(keyset);
    log(`bound ${count} shortcut keys`);
  } catch (e) {
    log(`cannot bind shortcuts: ${e}`, "error");
  }
}

// ---------------------------------------------------------------------------------------
// Extensions
// ---------------------------------------------------------------------------------------

function sendExtensions() {
  emit({ type: "extensions", list: Array.from(installed.values()) });
}

async function installExtension(dir) {
  if (!dir) {
    return;
  }
  let addon;
  try {
    const file = Cc["@mozilla.org/file/local;1"].createInstance(Ci.nsIFile);
    file.initWithPath(dir);
    const { AddonManager } = ChromeUtils.importESModule(
      "resource://gre/modules/AddonManager.sys.mjs"
    );
    addon = await AddonManager.installTemporaryAddon(file);
  } catch (e) {
    log(`installing ${dir} failed: ${e}`, "error");
    emit({ type: "extension-error", path: dir, error: String(e) });
    return;
  }
  installed.set(addon.id, {
    id: addon.id,
    name: addon.name,
    version: addon.version,
    path: dir,
    active: !!addon.isActive,
  });
  log(`installed ${addon.id} ${addon.version}`);
  sendExtensions();
}

// ---------------------------------------------------------------------------------------
// The tabbrowser stand-in the extension APIs expect
// ---------------------------------------------------------------------------------------

// Every host tab is a real <tab> element in the hidden <tabs> container, and its tabbrowser
// fields are defined on the element itself (decorateNativeTab). What the runtime's tab
// tracker and the tabs API read from window.gBrowser is the list of those tabs, the
// selected one, opening and closing a tab, and progress listeners that pass the tab's
// browser as the first argument of each callback.
const tabProgressListeners = new Set();
const progressAdapters = new Map();

function selectedHostTab() {
  if (activeTab) {
    return activeTab;
  }
  if (!tabsEl || tabsEl.children.length === 0) {
    return null;
  }
  return tabByNative.get(tabsEl.children[0]) || null;
}

function attachProgressListener(tab, listener) {
  let perBrowser = progressAdapters.get(listener);
  if (!perBrowser) {
    perBrowser = new Map();
    progressAdapters.set(listener, perBrowser);
  }
  if (perBrowser.has(tab.browser)) {
    return;
  }
  const browser = tab.browser;
  const adapter = {
    QueryInterface: ChromeUtils.generateQI([
      "nsIWebProgressListener",
      "nsISupportsWeakReference",
    ]),
    onLocationChange(webProgress, request, location) {
      listener.onLocationChange?.(browser, webProgress, request, location);
    },
    onStateChange(webProgress, request, stateFlags, status) {
      listener.onStateChange?.(browser, webProgress, request, stateFlags, status);
    },
    onProgressChange() {},
    onStatusChange() {},
    onSecurityChange() {},
    onContentBlockingEvent() {},
    onRefreshAttempted() {},
  };
  perBrowser.set(browser, adapter);
  try {
    browser.addProgressListener(adapter, Ci.nsIWebProgress.NOTIFY_ALL);
  } catch (e) {
    perBrowser.delete(browser);
    if (perBrowser.size === 0) {
      progressAdapters.delete(listener);
    }
    log(`progress listener not attached: ${e}`, "warn");
  }
}

function moveHostTab(tab, index) {
  if (!tabsEl) {
    return;
  }
  const children = tabsEl.children;
  const current = Array.prototype.indexOf.call(children, tab.nativeTab);
  if (current < 0) {
    return;
  }
  const wanted = Math.max(0, Math.min(index, children.length - 1));
  if (wanted === current) {
    return;
  }
  const reference = children[wanted];
  if (wanted < current) {
    tabsEl.insertBefore(tab.nativeTab, reference);
  } else {
    tabsEl.insertBefore(tab.nativeTab, reference.nextSibling);
  }
  reindexTabs();
  dispatchTabEvent(tab, "TabMove", {
    previousTabState: { tabIndex: current },
    currentTabState: { tabIndex: wanted },
  });
  emitTabsOrder();
}

function emitTabsOrder() {
  if (!tabsEl) {
    return;
  }
  const ids = [];
  const children = tabsEl.children;
  for (let i = 0; i < children.length; i++) {
    const tab = tabByNative.get(children[i]);
    if (tab) {
      ids.push(tab.id);
    }
  }
  emit({ type: "tabs-ordered", tabs: ids });
}

// Mix moved tabs in its strip: the host's tabs follow the order of the Gecko ones, so the
// tabs API sees the order the reader does. Nothing is reported back - Mix gave the order.
function applyHostOrder(ids) {
  if (!tabsEl) {
    return;
  }
  const wanted = [];
  for (const raw of ids || []) {
    const tab = hostTabs.get(String(raw));
    if (tab && !wanted.includes(tab)) {
      wanted.push(tab);
    }
  }
  for (const tab of hostTabs.values()) {
    if (!wanted.includes(tab)) {
      wanted.push(tab);
    }
  }
  const before = new Map();
  for (const tab of wanted) {
    before.set(tab.id, Array.prototype.indexOf.call(tabsEl.children, tab.nativeTab));
  }
  for (const tab of wanted) {
    tabsEl.appendChild(tab.nativeTab);
  }
  reindexTabs();
  for (const tab of wanted) {
    const from = before.get(tab.id);
    const to = Array.prototype.indexOf.call(tabsEl.children, tab.nativeTab);
    if (from !== to) {
      dispatchTabEvent(tab, "TabMove", {
        previousTabState: { tabIndex: from },
        currentTabState: { tabIndex: to },
      });
    }
  }
}

function installStandIn() {
  // tabs.create uses this when the extension names no address; the host has no new tab
  // page of the runtime's own, so a fresh tab starts on about:blank.
  window.BROWSER_NEW_TAB_URL = "about:blank";
  window.ZoomManager = {
    getZoomForBrowser(browser) {
      const zoom = browser ? browser.fullZoom : 1;
      return Math.round((zoom || 1) * 100);
    },
    setZoomForBrowser(browser, options) {
      if (!browser) {
        return;
      }
      if (options && options.reset) {
        browser.fullZoom = 1;
      } else if (options && typeof options.value === "number" && options.value > 0) {
        browser.fullZoom = options.value / 100;
      }
    },
    getZoomForOrigin: () => 100,
    setZoomForOrigin() {},
  };
  window.gBrowser = {
    documentGlobal: window,
    isBrowserPrivate: false,
    get tabs() {
      return tabsEl ? Array.from(tabsEl.children) : [];
    },
    get selectedTabs() {
      const current = selectedHostTab();
      return current ? [current.nativeTab] : [];
    },
    set selectedTabs(list) {
      const wanted = new Set(Array.isArray(list) ? list : Array.from(list || []));
      for (const tab of hostTabs.values()) {
        tab.nativeTab.multiselected = wanted.has(tab.nativeTab);
      }
    },
    get selectedTab() {
      const current = selectedHostTab();
      return current ? current.nativeTab : null;
    },
    set selectedTab(value) {
      const tab = value ? tabByNative.get(value) : null;
      if (tab) {
        selectHostTab(tab);
      }
    },
    get selectedBrowser() {
      const current = selectedHostTab();
      return current ? current.browser : null;
    },
    get pinnedTabCount() {
      let count = 0;
      for (const tab of hostTabs.values()) {
        if (tab.nativeTab.pinned) {
          count++;
        }
      }
      return count;
    },
    get tabContainer() {
      return { addEventListener() {}, removeEventListener() {} };
    },
    isTab(value) {
      return !!(value && tabByNative.has(value));
    },
    getBrowserForTab(t) {
      return t ? t.linkedBrowser : null;
    },
    getTabForBrowser(b) {
      const tab = tabForBrowserElement(b);
      return tab ? tab.nativeTab : null;
    },
    getIcon(nativeTab) {
      const tab = nativeTab ? tabByNative.get(nativeTab) : null;
      return (tab && tab.iconURL) || null;
    },
    setIcon(nativeTab, url) {
      // The page's favicon arrives here through the runtime's link handler actor.
      const tab = nativeTab ? tabByNative.get(nativeTab) : null;
      if (!tab) {
        return;
      }
      tab.iconURL = url ? String(url) : "";
      tab.nativeTab.image = tab.iconURL;
      if (tab.iconURL) {
        emit({ type: "icon", tab: tab.id, url: tab.iconURL });
      }
    },
    getSuccessor: () => null,
    setSuccessor(nativeTab, successor) {
      if (nativeTab) {
        nativeTab.successor = successor || null;
      }
    },
    getTabSharingState() {
      return { camera: false, microphone: false, screen: false };
    },
    addTab(url, options = {}) {
      const target = typeof url === "string" && url ? url : window.BROWSER_NEW_TAB_URL;
      const id = String(nextTabNumber++);
      const tab = createHostTab(id, target, { active: false, emitOpened: false });
      emit({ type: "tab-opened", tab: tab.id, url: target });
      if (options.pinned) {
        tab.nativeTab.pinned = true;
      }
      if (typeof options.tabIndex === "number" && options.tabIndex >= 0) {
        moveHostTab(tab, options.tabIndex);
      }
      return tab.nativeTab;
    },
    removeTab(nativeTab) {
      const tab = nativeTab ? tabByNative.get(nativeTab) : null;
      if (tab) {
        // Mix receives `tab-closed` and decides which of its tabs follows.
        removeHostTab(tab);
      }
    },
    removeTabs(list) {
      for (const nativeTab of Array.from(list || [])) {
        const tab = nativeTab ? tabByNative.get(nativeTab) : null;
        if (tab) {
          removeHostTab(tab);
        }
      }
    },
    moveTabTo(nativeTab, moveOptions = {}) {
      const tab = nativeTab ? tabByNative.get(nativeTab) : null;
      if (!tab) {
        return;
      }
      const index = typeof moveOptions.tabIndex === "number" ? moveOptions.tabIndex : 0;
      moveHostTab(tab, index);
    },
    pinTab(nativeTab) {
      if (nativeTab) {
        nativeTab.pinned = true;
      }
    },
    unpinTab(nativeTab) {
      if (nativeTab) {
        nativeTab.pinned = false;
      }
    },
    addToMultiSelectedTabs(nativeTab) {
      if (nativeTab) {
        nativeTab.multiselected = true;
      }
    },
    removeFromMultiSelectedTabs(nativeTab) {
      if (nativeTab) {
        nativeTab.multiselected = false;
      }
    },
    lockClearMultiSelectionOnce() {},
    showTab(nativeTab) {
      if (nativeTab) {
        nativeTab.hidden = false;
      }
    },
    hideTab(nativeTab) {
      if (nativeTab) {
        nativeTab.hidden = true;
      }
    },
    prepareDiscardBrowser() {
      return Promise.resolve();
    },
    // The host keeps one process for its pages and does not unload a tab's document to
    // save memory: a discarded tab would have to be rebuilt from session data Mix does
    // not keep for it.
    discardBrowser() {},
    warmupTab() {},
    duplicateTab(nativeTab, restore, duplicateOptions = {}) {
      const tab = nativeTab ? tabByNative.get(nativeTab) : null;
      if (!tab) {
        throw new Error("no such tab");
      }
      let url = window.BROWSER_NEW_TAB_URL;
      try {
        url = tab.browser.currentURI ? tab.browser.currentURI.spec : url;
      } catch (e) {
        // the tab has no document to copy
      }
      const id = String(nextTabNumber++);
      const copy = createHostTab(id, url, { active: false, emitOpened: false });
      emit({ type: "tab-opened", tab: copy.id, url });
      copy.nativeTab.pinned = tab.nativeTab.pinned;
      if (typeof duplicateOptions.tabIndex === "number" && duplicateOptions.tabIndex >= 0) {
        moveHostTab(copy, duplicateOptions.tabIndex);
      }
      if (!duplicateOptions.inBackground) {
        selectHostTab(copy);
      }
      // tabs.duplicate waits for this event to report the new tab back.
      Promise.resolve().then(() => {
        if (hostTabs.get(id) === copy) {
          copy.nativeTab.dispatchEvent(new CustomEvent("SSTabRestoring"));
        }
      });
      return copy.nativeTab;
    },
    replaceInSuccession(tab, successor) {
      return successor || null;
    },
    _insertBrowser() {},
    addTabsProgressListener(listener) {
      tabProgressListeners.add(listener);
      for (const tab of hostTabs.values()) {
        attachProgressListener(tab, listener);
      }
    },
    removeTabsProgressListener(listener) {
      tabProgressListeners.delete(listener);
      const perBrowser = progressAdapters.get(listener);
      if (!perBrowser) {
        return;
      }
      for (const [browser, adapter] of perBrowser) {
        try {
          browser.removeProgressListener(adapter);
        } catch (e) {
          // the browser is already gone
        }
      }
      progressAdapters.delete(listener);
    },
    addEventListener() {},
    removeEventListener() {},
  };
  // tabs.create waits for the "browser-delayed-startup-finished" notification while this
  // flag is missing, and the host never sends it.
  window.gBrowserInit = {
    isAdoptingTab: () => false,
    getTabToAdopt: () => null,
    delayedStartupFinished: true,
  };
  window.gURLBar = { select() {} };
}

// ---------------------------------------------------------------------------------------
// Diagnostics
// ---------------------------------------------------------------------------------------

// The API host reports a failed call only as "An unexpected error occurred", so the host
// remembers which calls an extension made and logs the ones that fail.
function watchApiCalls() {
  try {
    const { ParentAPIManager, apiManager } = ChromeUtils.importESModule(
      "resource://gre/modules/ExtensionParent.sys.mjs"
    ).ExtensionParent;
    // The conduit keeps its own reference to recvAPICall, so failing calls are caught one
    // level below: every API function is invoked through the callable of callAndLog.
    const callAndLog = ParentAPIManager.callAndLog;
    ParentAPIManager.callAndLog = (context, data, callable) => {
      const id = context.extension ? context.extension.id : "?";
      const path = data && data.path ? String(data.path) : "?";
      if (!apiCalls.has(id)) {
        apiCalls.set(id, new Set());
      }
      apiCalls.get(id).add(path);
      const failed = e => log(`api call ${id} ${path} failed: ${e}`, "warn");
      return callAndLog.call(ParentAPIManager, context, data, () => {
        try {
          const result = callable();
          if (result && typeof result.then === "function") {
            return result.catch(e => {
              failed(e);
              throw e;
            });
          }
          return result;
        } catch (e) {
          failed(e);
          throw e;
        }
      });
    };
    apiManager.on("proxy-context-load", (...args) => {
      const shown = args.map(arg => {
        if (typeof arg === "string") {
          return arg;
        }
        const id = (arg.extension && arg.extension.id) || (arg.addon && arg.addon.id) || "?";
        return `${id} view=${arg.viewType} kind=${arg.constructor.name}`;
      });
      log(`extension context ${shown.join(" | ")}`, "debug");
    });
  } catch (e) {
    log(`api call watcher not installed: ${e}`, "warn");
  }
}

// Console messages carry the real cause of errors that reach an extension without a name.
// The host forwards each distinct one once, up to a limit, so a noisy extension cannot
// flood Mix's log.
function watchConsole() {
  const seen = new Set();
  Services.console.registerListener({
    QueryInterface: ChromeUtils.generateQI(["nsIConsoleListener"]),
    observe(message) {
      const text = message.errorMessage || String(message);
      if (
        seen.size >= MAX_CONSOLE_MESSAGES ||
        text.includes("mix-gecko |") ||
        // A popup handed to Mix is refused with an abort so the runtime opens no window
        // of its own; Mix already has the address from the popup event.
        text.includes("NS_ERROR_ABORT: opened by Mix")
      ) {
        return;
      }
      let where = "";
      try {
        const error = message.QueryInterface(Ci.nsIScriptError);
        where = ` @ ${error.sourceName}:${error.lineNumber}`;
      } catch (e) {
        // not a script error
      }
      const line = `${text}${where}`;
      if (seen.has(line)) {
        return;
      }
      seen.add(line);
      log(`console: ${line}`, "warn");
    },
  });
}

function reportDiagnostics() {
  const calls = {};
  for (const [id, paths] of apiCalls) {
    calls[id] = Array.from(paths).sort();
  }
  emit({ type: "report", apiCalls: calls, extensions: Array.from(installed.values()) });
}

// ---------------------------------------------------------------------------------------
// Startup and shutdown
// ---------------------------------------------------------------------------------------

function quit(reason) {
  bridge.stopped = true;
  log(`quitting: ${reason}`);
  try {
    Services.startup.quit(Ci.nsIAppStartup.eForceQuit);
  } catch (e) {
    // nothing more can be done
  }
}

async function main() {
  openLogFile();
  log(`host starting, command channel ${config.url || "(none)"}`);
  if (configError) {
    log(`MIX_GECKO_TABS or MIX_GECKO_EXTENSIONS is not valid: ${configError}`, "error");
  }

  tabsEl = document.getElementById("tabs");
  viewsEl = document.getElementById("views");
  installStandIn();
  watchFullscreen();
  watchHostDownloads();
  watchConsole();
  watchApiCalls();

  if (config.url && config.token) {
    channelOpen = true;
    for (const payload of queued.splice(0)) {
      bridge.event(payload);
    }
  } else {
    log("no command channel configured; the host runs on its own", "warn");
  }

  // Mix passes its Gecko tabs in MIX_GECKO_TABS; a host started without them (a probe,
  // or a shell opened by hand) gets one tab on the home address. The tabs have to exist
  // before the extensions start: their tab tracker and the tabs API look at
  // window.gBrowser while the background page is still loading.
  const specs = config.tabs.length
    ? config.tabs
    : [{ tab: "1", url: config.home || "about:blank", active: true }];
  const created = [];
  for (const spec of specs) {
    if (hostTabs.has(spec.tab)) {
      log(`tab ${spec.tab} is listed twice`, "warn");
      continue;
    }
    created.push(
      createHostTab(spec.tab, spec.url || "about:blank", { active: false, emitOpened: false })
    );
  }
  if (created.length === 0) {
    created.push(createHostTab("1", "about:blank", { active: false, emitOpened: false }));
  }
  const activeSpec = specs.find(spec => spec.active && hostTabs.has(spec.tab));
  const initial = (activeSpec && hostTabs.get(activeSpec.tab)) || created[0];
  // Mix named these tabs itself, so it already has them and is not told about them again.
  selectHostTab(initial, { notifyMix: false });

  if (channelOpen) {
    emit({
      type: "ready",
      runtime: Services.appinfo.version,
      app: Services.appinfo.name,
    });
    bridge.run();
  }

  for (const dir of config.extensions) {
    await installExtension(dir);
  }
}

// The link handler that reports a page's favicon is registered by the Firefox front end,
// which the host does not load, and a full-page capture needs the page's size from its
// content process. Both run through the page info actor, registered here before the first
// <browser> element is created and the content process for the page starts.
function registerActors() {
  try {
    ChromeUtils.registerWindowActor("MixPageInfo", {
      parent: { esModuleURI: "chrome://app/content/MixPageInfoParent.sys.mjs" },
      child: {
        esModuleURI: "chrome://app/content/MixPageInfoChild.sys.mjs",
        events: {
          DOMHeadElementParsed: {},
          DOMLinkAdded: {},
          DOMLinkChanged: {},
          pageshow: {},
          pagehide: { createActor: false },
        },
      },
    });
  } catch (e) {
    log(`the page info actor is not available: ${e}`, "warn");
  }
  try {
    ChromeUtils.registerWindowActor("MixFullscreen", {
      parent: { esModuleURI: "chrome://app/content/MixFullscreenParent.sys.mjs" },
      child: {
        esModuleURI: "chrome://app/content/MixFullscreenChild.sys.mjs",
        events: {
          "MozDOMFullscreen:Request": {},
          "MozDOMFullscreen:Entered": {},
          "MozDOMFullscreen:Exited": {},
          "MozDOMFullscreen:Exit": {},
        },
      },
      messageManagerGroups: ["browsers"],
      allFrames: true,
    });
  } catch (e) {
    log(`the fullscreen actor is not available: ${e}`, "warn");
  }
}

// The remote browsers are handed the window's browserDOMWindow when they are created, and
// this script runs before the window's markup is parsed, so the object has to be in place
// now rather than in main(): one installed afterwards is never asked about a page's popups.
registerActors();
registerDownloadHandler();
registerPermissionPrompt();
window.__mixShortcut = combo => emit({ type: "shortcut", combo });
window.__mixLog = (text, level) => log(String(text), level || "warn");
installBrowserDOMWindow();

window.addEventListener("load", () => {
  main().catch(e => {
    log(`host failed: ${e}`, "error");
    setTimeout(() => quit("the host could not start"), 2000);
  });
});
