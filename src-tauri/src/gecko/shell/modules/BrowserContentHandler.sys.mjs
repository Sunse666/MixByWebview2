// Default command-line handler of the Mix Gecko host.
//
// An official Firefox build registers its default command-line handler as a static
// component and imports it from resource:///modules/BrowserContentHandler.sys.mjs, which
// lives in Firefox's app omni.ja. An app started with -app has to supply the module itself;
// without it the runtime finds no default handler and exits before any window opens. The
// two exported constructors are the names the static registration uses.
//
// The module loads the toolkit's actor manager, sets the preferences the host depends on
// and opens the host window.

const CHROME_URL = "chrome://app/content/browser.xhtml";

function report(text) {
  try {
    Cu.reportError("mix-gecko | " + text);
  } catch (e) {
    // no error reporting in this scope
  }
}

// Registering the toolkit's window and process actors is a side effect of loading the actor
// manager, and nothing loads it in an embedded app. Without it the content processes have no
// Conduits actor, which extension messaging goes through.
try {
  ChromeUtils.importESModule("resource://gre/modules/ActorManagerParent.sys.mjs");
} catch (e) {
  report(`loading the actor manager failed: ${e}`);
}

// The default preferences of a custom app are not always picked up, so the host sets what it
// needs here as well: unpacked extensions do not have to be signed and dump() output reaches
// the terminal.
try {
  const prefs = Cc["@mozilla.org/preferences-service;1"].getService(Ci.nsIPrefBranch);
  for (const [name, value] of [
    ["browser.dom.window.dump.enabled", true],
    ["devtools.console.stdout.content", true],
    ["extensions.autoDisableScopes", 0],
    ["xpinstall.signatures.required", false],
  ]) {
    try {
      if (prefs.prefIsLocked(name)) {
        prefs.unlockPref(name);
      }
      if (Number.isInteger(value)) {
        prefs.setIntPref(name, value);
      } else {
        prefs.setBoolPref(name, value);
      }
    } catch (e) {
      report(`setting ${name} failed: ${e.result}`);
    }
  }

  // An app started with -app carries its own name and version in the default user agent
  // ("MixGeckoHost/0.4.0" instead of "Firefox/153.0"), and sites that look at the browser in
  // it treat it as an old unknown one - bilibili redirects to its "browser is too old" page.
  // The major version of the runtime is what an official build puts in its user agent, so
  // the agent is put together from it (the platform version is 153.0 on ESR 153.9.0).
  // An app started with -app carries its own name and version in the default user agent
  // ("MixGeckoHost/0.4.0" instead of "Firefox/153.0"), and sites that look at the browser in
  // it treat it as an old unknown one - bilibili redirects to its "browser is too old" page.
  // An official build's user agent carries the major version of the runtime (153.0 for ESR
  // 153.9.0), so the same agent is put together here from the platform version.
  try {
    const info = Cc["@mozilla.org/xre/app-info;1"].getService(Ci.nsIXULAppInfo);
    const major = /^(\d+)/.exec(info.platformVersion || "");
    if (!major) {
      throw new Error(`no version in ${info.platformVersion}`);
    }
    const version = `${major[1]}.0`;
    prefs.setCharPref(
      "general.useragent.override",
      `Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:${version}) Gecko/20100101 Firefox/${version}`
    );
  } catch (e) {
    report(`setting the user agent failed: ${e}`);
  }
} catch (e) {
  report(`getting the preference service failed: ${e}`);
}

let opened = false;

export function nsBrowserContentHandler() {}

nsBrowserContentHandler.prototype = {
  QueryInterface: ChromeUtils.generateQI([
    "nsICommandLineHandler",
    "nsIContentHandler",
    "nsICommandLineValidator",
  ]),

  /* nsICommandLineHandler */
  handle(cmdLine) {
    // The runtime runs the default handler more than once during startup.
    if (opened) {
      return;
    }
    opened = true;
    try {
      Cc["@mozilla.org/embedcomp/window-watcher;1"]
        .getService(Ci.nsIWindowWatcher)
        .openWindow(null, CHROME_URL, "_blank", "chrome,dialog=no,all", null);
      report("host window requested");
    } catch (e) {
      report(`opening the host window failed: ${e}`);
    }
  },

  get helpInfo() {
    return "";
  },

  /* nsIContentHandler: let the docshell load the document the normal way */
  handleContent(contentType, context, request) {
    throw new Components.Exception("", Cr.NS_ERROR_WONT_HANDLE_CONTENT);
  },

  /* nsICommandLineValidator */
  validate(cmdLine) {},
};

export function nsDefaultCommandLineHandler() {}

nsDefaultCommandLineHandler.prototype = {
  QueryInterface: ChromeUtils.generateQI(["nsICommandLineHandler"]),

  handle(cmdLine) {},

  get helpInfo() {
    return "";
  },
};
