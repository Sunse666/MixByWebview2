// Window script of the Mix Gecko host (chrome://app/content/browser.xhtml).
//
// The host runs inside an official Firefox ESR build that Mix starts with -app. It owns one
// remote <browser>, loads unpacked extensions for the session and talks to Mix over a local
// HTTP channel: commands are long-polled from Mix, events are posted to it.
//
// The page runs in the extension process (remoteType="extension"), so a page an extension
// opens is a privileged extension page; ordinary pages share that process because the host
// has a single <browser>.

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
  extensions: [],
  logFile: readEnv("MIX_GECKO_LOG"),
};

let configError = "";
try {
  const list = JSON.parse(readEnv("MIX_GECKO_EXTENSIONS") || "[]");
  if (Array.isArray(list)) {
    config.extensions = list.filter(entry => typeof entry === "string" && entry);
  }
} catch (e) {
  configError = String(e);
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

let browserEl = null;
let loading = false;
let channelOpen = false;
let logStream = null;
const queued = [];
const installed = new Map();
const apiCalls = new Map();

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
    case "navigate":
      navigate(command.url);
      break;
    case "go-back":
      browserEl.goBack();
      break;
    case "go-forward":
      browserEl.goForward();
      break;
    case "reload":
      browserEl.reload();
      break;
    case "stop":
      browserEl.stop();
      break;
    case "install-extension":
      await installExtension(command.path);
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

// ---------------------------------------------------------------------------------------
// The page
// ---------------------------------------------------------------------------------------

function reportState() {
  let url = "";
  let title = "";
  let canGoBack = false;
  let canGoForward = false;
  try {
    url = browserEl.currentURI ? browserEl.currentURI.spec : "";
    title = browserEl.contentTitle || "";
    canGoBack = !!browserEl.canGoBack;
    canGoForward = !!browserEl.canGoForward;
  } catch (e) {
    // the browser is not ready yet
  }
  emit({ type: "state", url, title, loading, canGoBack, canGoForward });
}

function watchPage() {
  const { STATE_START, STATE_STOP, STATE_IS_NETWORK } = Ci.nsIWebProgressListener;
  const listener = {
    QueryInterface: ChromeUtils.generateQI([
      "nsIWebProgressListener",
      "nsISupportsWeakReference",
    ]),
    onLocationChange(webProgress) {
      if (webProgress.isTopLevel) {
        reportState();
      }
    },
    onStateChange(webProgress, request, stateFlags) {
      if (!webProgress.isTopLevel || !(stateFlags & STATE_IS_NETWORK)) {
        return;
      }
      if (stateFlags & STATE_START) {
        loading = true;
      } else if (stateFlags & STATE_STOP) {
        loading = false;
      } else {
        return;
      }
      reportState();
    },
    onProgressChange() {},
    onStatusChange() {},
    onSecurityChange() {},
    onContentBlockingEvent() {},
    onRefreshAttempted() {},
  };
  browserEl.addProgressListener(listener, Ci.nsIWebProgress.NOTIFY_ALL);
  // The page is in another process, and its title reaches the element as `pagetitlechanged`,
  // which is what Firefox's own tab strip listens for. `DOMTitleChanged` is the event of a
  // document in this process and never comes here: a title the page sets after it has loaded
  // - from its own script, from a content script, from a single page app - used to go
  // unnoticed, and the tab kept the title the page had when it finished loading.
  browserEl.addEventListener("pagetitlechanged", () => reportState());
}

function navigate(url) {
  if (!url) {
    return;
  }
  try {
    browserEl.loadURI(Services.io.newURI(url), {
      triggeringPrincipal: Services.scriptSecurityManager.getSystemPrincipal(),
    });
  } catch (e) {
    log(`cannot load ${url}: ${e}`, "error");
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
// The tab stand-in the extension APIs expect
// ---------------------------------------------------------------------------------------

function makeTab(browser) {
  return {
    linkedBrowser: browser,
    browser,
    // The tab wrapper of ext-browser.js reads these: index is nativeTab._tPos and a tab
    // counts as discarded when it has no linkedPanel.
    linkedPanel: browser,
    _tPos: 0,
    soundPlaying: false,
    muted: false,
    muteReason: null,
    lastAccessed: 0,
    pinned: false,
    multiselected: false,
    successor: null,
    group: null,
    splitview: null,
    ownerGlobal: window,
    documentGlobal: window,
    ownerDocument: document,
    parentNode: document.documentElement,
    active: true,
    selected: true,
    hidden: false,
    index: 0,
    id: 1,
    isConnected: true,
    openerTab: null,
    getRootNode: () => document,
    getAttribute: () => null,
    setAttribute() {},
    removeAttribute() {},
    hasAttribute: () => false,
    addEventListener() {},
    removeEventListener() {},
    dispatchEvent: () => true,
    querySelector: () => null,
    querySelectorAll: () => [],
    contains: () => false,
    classList: { add() {}, remove() {}, contains: () => false, toggle() {} },
    style: {},
    click() {},
    focus() {},
    toggleMuteAudio() {},
  };
}

function installStandIn(browser) {
  const tab = makeTab(browser);
  const progressListeners = new Map();
  window.gBrowser = {
    documentGlobal: window,
    tabs: [tab],
    selectedTabs: [tab],
    selectedTab: tab,
    selectedBrowser: browser,
    tabContainer: { addEventListener() {}, removeEventListener() {} },
    getBrowserForTab: t => t.linkedBrowser,
    getTabForBrowser: b => (b === browser ? tab : null),
    getIcon: () => null,
    getSuccessor: () => null,
    getTabSharingState: () => ({ camera: false, microphone: false, screen: false }),
    // There is one browser only, so a tab an extension opens loads in it.
    addTab(url, options = {}) {
      try {
        browser.loadURI(Services.io.newURI(url), {
          triggeringPrincipal:
            options.triggeringPrincipal ||
            Services.scriptSecurityManager.getSystemPrincipal(),
        });
      } catch (e) {
        log(`addTab ${url} failed: ${e}`, "error");
        throw e;
      }
      return tab;
    },
    removeTab() {},
    // The tabs API expects tabbrowser's calling convention: the browser is the first
    // argument of every progress callback.
    addTabsProgressListener(listener) {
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
      progressListeners.set(listener, adapter);
      browser.addProgressListener(adapter, Ci.nsIWebProgress.NOTIFY_ALL);
    },
    removeTabsProgressListener(listener) {
      const adapter = progressListeners.get(listener);
      if (adapter) {
        browser.removeProgressListener(adapter);
        progressListeners.delete(listener);
      }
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
      if (seen.size >= MAX_CONSOLE_MESSAGES || text.includes("mix-gecko |")) {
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
    log(`MIX_GECKO_EXTENSIONS is not a list of paths: ${configError}`, "error");
  }

  browserEl = document.getElementById("content");
  if (!browserEl.isRemoteBrowser) {
    browserEl.remote = true;
  }
  installStandIn(browserEl);
  watchPage();
  watchConsole();
  watchApiCalls();

  if (config.url && config.token) {
    channelOpen = true;
    for (const payload of queued.splice(0)) {
      bridge.event(payload);
    }
    emit({
      type: "ready",
      runtime: Services.appinfo.version,
      app: Services.appinfo.name,
    });
    bridge.run();
  } else {
    log("no command channel configured; the host runs on its own", "warn");
  }

  // The tab has to exist before the extensions start: their tab tracker and the tabs API
  // look at window.gBrowser while the background page is still loading.
  for (const dir of config.extensions) {
    await installExtension(dir);
  }
  if (config.home) {
    navigate(config.home);
  }
  reportState();
}

window.addEventListener("load", () => {
  main().catch(e => {
    log(`host failed: ${e}`, "error");
    setTimeout(() => quit("the host could not start"), 2000);
  });
});
