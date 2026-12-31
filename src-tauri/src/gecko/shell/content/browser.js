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
    case "set-zoom":
      setZoom(command.level);
      break;
    case "find":
      findInPage(command.text, command.backward, command.restart);
      break;
    case "print":
      await printPage();
      break;
    case "set-muted":
      setMuted(!!command.muted);
      break;
    case "screenshot":
      await screenshot(!!command.full);
      break;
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
      if (!loading) {
        notePageStopped();
      }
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
  browserEl.addEventListener("pagetitlechanged", () => {
    reportState();
    noteTitleChanged();
  });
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
let pendingVisit = null;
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

function settlePendingVisit(title) {
  if (!pendingVisit) {
    return;
  }
  const visit = pendingVisit;
  pendingVisit = null;
  clearTimeout(visit.timer);
  queueVisit(visit.url, title || "");
}

function notePageStopped() {
  let url = "";
  let title = "";
  try {
    url = browserEl.currentURI ? browserEl.currentURI.spec : "";
    title = browserEl.contentTitle || "";
  } catch (e) {
    return;
  }
  // A page still waiting for its title has been left behind by this load.
  if (pendingVisit && pendingVisit.url !== url) {
    settlePendingVisit("");
  }
  if (!/^https?:/i.test(url) || pendingVisit) {
    return;
  }
  if (title) {
    queueVisit(url, title);
    return;
  }
  pendingVisit = { url, timer: 0 };
  pendingVisit.timer = setTimeout(() => {
    if (pendingVisit && pendingVisit.url === url) {
      let late = "";
      try {
        late = browserEl.contentTitle || "";
      } catch (e) {
        // the page is gone
      }
      settlePendingVisit(late);
    }
  }, HISTORY_TITLE_WAIT_MS);
}

function noteTitleChanged() {
  if (!pendingVisit) {
    return;
  }
  let title = "";
  try {
    title = browserEl.contentTitle || "";
  } catch (e) {
    return;
  }
  if (title) {
    settlePendingVisit(title);
  }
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

function setZoom(level) {
  const value = Number(level);
  if (!Number.isFinite(value) || value <= 0) {
    return;
  }
  try {
    browserEl.fullZoom = value;
  } catch (e) {
    log(`cannot zoom to ${level}: ${e}`, "error");
  }
}

// The page's own finder, the one Firefox's find bar drives: it runs in the content process
// and reports each match back as a find result. A fresh query starts at the top of the page;
// a repeat steps from the match on screen.
let findReady = false;

function installFinder() {
  try {
    browserEl.finder.addResultListener({
      onFindResult(data) {
        emit({
          type: "find-result",
          found: data.result !== Ci.nsITypeAheadFind.FIND_NOTFOUND,
        });
      },
    });
    findReady = true;
  } catch (e) {
    log(`find is not available: ${e}`, "warn");
  }
}

function findInPage(text, backward, restart) {
  if (!findReady || typeof text !== "string" || text.length === 0) {
    return;
  }
  try {
    if (restart) {
      browserEl.finder.fastFind(text, false, true);
    } else {
      browserEl.finder.findAgain(text, !!backward, false, true);
    }
  } catch (e) {
    log(`cannot search the page: ${e}`, "error");
    emit({ type: "find-result", found: false });
  }
}

// Prints the page on screen the way the rest of the app does: the system print dialog, then
// the job goes to the runtime's print engine. Firefox's own print UI (PrintUtils) needs the
// tab-modal dialog box of a tabbrowser, which this window does not have; the dialog service
// and BrowsingContext.print are all it takes to print without it.
async function printPage() {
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
    await browserEl.browsingContext.print(printSettings);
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
let audioPlaying = false;

function reportAudio() {
  let muted = false;
  try {
    muted = !!browserEl.audioMuted;
  } catch (e) {
    // no audio state to report yet
  }
  emit({ type: "audio", playing: audioPlaying, muted });
}

function watchAudio() {
  try {
    browserEl.addEventListener("DOMAudioPlaybackStarted", () => {
      audioPlaying = true;
      reportAudio();
    });
    browserEl.addEventListener("DOMAudioPlaybackStopped", () => {
      audioPlaying = false;
      reportAudio();
    });
  } catch (e) {
    log(`audio state is not available: ${e}`, "warn");
  }
}

function setMuted(muted) {
  try {
    if (muted) {
      browserEl.mute();
    } else {
      browserEl.unmute();
    }
  } catch (e) {
    log(`cannot change mute: ${e}`, "error");
  }
  reportAudio();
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

async function screenshot(full) {
  try {
    const bc = browserEl.browsingContext;
    const wgp = bc && bc.currentWindowGlobal;
    if (!wgp || typeof wgp.drawSnapshot !== "function") {
      throw new Error("the runtime cannot capture the page");
    }
    const dpr = window.devicePixelRatio || 1;
    const zoom = browserEl.fullZoom || 1;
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
    emit({ type: "screenshot", path });
    log(`captured the page into ${path}`);
  } catch (e) {
    log(`cannot capture the page: ${e}`, "error");
    emit({ type: "screenshot-failed", error: String(e) });
  }
}

// A page that opens a window of its own (a target=_blank link, window.open) comes through
// the window's browserDOMWindow. The host has one browser only, so the address is handed to
// Mix to open in a tab of its own; the current window stays on its page. A refusal is an
// error rather than a null answer, because a null answer lets the window watcher fall back
// to opening a blank window of the runtime's own.
function installBrowserDOMWindow() {
  const refuse = () => {
    throw Components.Exception("opened by Mix", Cr.NS_ERROR_ABORT);
  };
  const openFromPage = (uri, where) => {
    try {
      const spec = uri ? uri.spec : "";
      if (where === Ci.nsIBrowserDOMWindow.OPEN_CURRENTWINDOW) {
        if (spec) {
          navigate(spec);
        }
        return browserEl.browsingContext;
      }
      if (spec && /^https?:/i.test(spec)) {
        emit({ type: "popup", url: spec });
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
      return 1;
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
  pendingDownloads.set(id, { launcher, url, name, target: "" });
  emit({ type: "download", id, url, name });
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
  pendingPermits.set(id, { request, origin, kind });
  emit({ type: "permission-request", id, origin, kind });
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

// The host has one remote browser and none of Firefox's tabbrowser, so a page's
// requestFullscreen is carried by the MixFullscreen actor pair: the parent turns it into
// the runtime's remote-frame fullscreen state, the window's own fullscreen events tell the
// content document to enter or leave, and Mix is told so it can hide its strip and give
// the page the whole window.
let fullscreenActive = false;

function fullscreenActor() {
  const bc = browserEl && browserEl.browsingContext;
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
      if (event.target !== browserEl) {
        return;
      }
      const actor = fullscreenActor();
      if (!actor) {
        document.exitFullscreen().catch(() => {});
        return;
      }
      actor.sendAsyncMessage("MixFullscreen:Entered", {});
      if (!fullscreenActive) {
        fullscreenActive = true;
        emit({ type: "fullscreen", on: true });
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
      fullscreenActive = false;
      const actor = fullscreenActor();
      if (actor) {
        actor.sendAsyncMessage("MixFullscreen:Exited", {});
      }
      emit({ type: "fullscreen", on: false });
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
  let iconURL = "";
  window.gBrowser = {
    documentGlobal: window,
    tabs: [tab],
    selectedTabs: [tab],
    selectedTab: tab,
    selectedBrowser: browser,
    tabContainer: { addEventListener() {}, removeEventListener() {} },
    getBrowserForTab: t => t.linkedBrowser,
    getTabForBrowser: b => (b === browser ? tab : null),
    getIcon: () => iconURL || null,
    setIcon(t, url) {
      // The page's favicon arrives here through the runtime's link handler actor.
      if (t !== tab) {
        return;
      }
      iconURL = url ? String(url) : "";
      tab.image = iconURL;
      if (iconURL) {
        emit({ type: "icon", url: iconURL });
      }
    },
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
    log(`MIX_GECKO_EXTENSIONS is not a list of paths: ${configError}`, "error");
  }

  browserEl = document.getElementById("content");
  if (!browserEl.isRemoteBrowser) {
    browserEl.remote = true;
  }
  // Firefox only lets the active tab enter fullscreen. The host has no tab strip to mark
  // its one browser as the tab on screen, and without this a page's requestFullscreen is
  // refused before it reaches the actor.
  try {
    browserEl.browsingContext.isActive = true;
  } catch (e) {
    log(`cannot activate the view: ${e}`, "warn");
  }
  installStandIn(browserEl);
  watchPage();
  watchFullscreen();
  watchHostDownloads();
  watchAudio();
  watchConsole();
  watchApiCalls();
  installFinder();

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

// The link handler that reports a page's favicon is registered by the Firefox front end,
// which the host does not load, and a full-page capture needs the page's size from its
// content process. Both run through the page info actor, registered here before the
// <browser> element is parsed and the content process for the page starts.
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

// The remote browser is handed the window's browserDOMWindow when it is created, and the
// script runs before the <browser> element is parsed, so the object has to be in place now
// rather than in main(): one installed afterwards is never asked about a page's popups.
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
