// The host window is opened by the command-line handler in
// modules/BrowserContentHandler.sys.mjs, not by a pref.

// Keep the runtime to itself: no first-run pages, no telemetry, no update checks and no
// session restore into a window that has no session store.
pref("browser.shell.checkDefaultBrowser", false);
pref("browser.startup.homepage_override.mstone", "ignore");
pref("browser.aboutwelcome.enabled", false);
pref("browser.tabs.warnOnClose", false);
pref("browser.sessionstore.resume_from_crash", false);
pref("datareporting.policy.dataSubmissionEnabled", false);
pref("datareporting.healthreport.uploadEnabled", false);
pref("toolkit.telemetry.reportingpolicy.firstRun", false);
pref("app.update.enabled", false);
pref("app.update.auto", false);

// Extensions are loaded from unpacked directories by the host itself, so the runtime has
// nothing to update or check against the blocklist. Left on, the add-on manager runs its
// background update and blocklist requests the first time an extension is installed; on a
// machine without a working connection to Mozilla's services that wait ended in a minute
// long pause before the first extension loaded.
pref("extensions.autoDisableScopes", 0);
pref("xpinstall.signatures.required", false);
pref("extensions.update.enabled", false);
pref("extensions.blocklist.enabled", false);

// Firefox sets this in its own default preferences. Without it the policy service does
// not treat a content process as the extension process, and an extension page loaded in
// a remote <browser> gets the reduced API set of a content script instead of a page.
pref("extensions.webextensions.remote", true);

// MV3 background service workers are gated by this static pref, which is mirrored into
// WebExtensionPolicy.backgroundServiceWorkerEnabled once at startup, so it has to be set
// in the default preferences. Release builds lock it to false, which only means such an
// extension is refused at install time.
pref("extensions.backgroundServiceWorker.enabled", true);

// Let the host write to stdout when one is attached.
pref("browser.dom.window.dump.enabled", true);
pref("devtools.console.stdout.content", true);

// The level of the Places logger, which Firefox defines in its own default preferences
// (browser/omni.ja). The logger names this pref when it is created, and a console instance
// throws when the pref it is given does not exist - an error in the host's log on every
// start, and in Mix's log with it.
pref("places.loglevel", "Error");

// The JSON viewer is a devtools page the host does not carry: without this the runtime
// still asks for its content sniffer at the first top level load and logs the failure.
pref("devtools.jsonview.enabled", false);
