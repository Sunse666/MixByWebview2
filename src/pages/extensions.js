import { setLanguage, t } from "../i18n.js";
import { toast, withFeedback, setFeedbackText } from "./feedback.js";
import { internalPage } from "../address.js";

const invoke = withFeedback(window.__TAURI__.core.invoke);
const { listen } = window.__TAURI__.event;

/**
 * Runs a command that opens something outside the page, and says why when it cannot.
 *
 * These used to end in `.catch(() => {})`, so a refused folder or a restart that did not
 * happen looked like a button that does nothing.
 */
function acts(command, args) {
  invoke(command, args).catch((error) => {
    const detail = (error && (error.message || error.code)) || String(error);
    toast(String(detail), true);
  });
}

const nav = document.getElementById("nav");
const main = document.getElementById("main");

/// The folder name an entry lives in, in the shape the Rust side gives the Chrome copy
/// (`slug` in `extensions/mod.rs`): it is how a Chrome build in crx/ pairs with its Firefox
/// build in gecko-extensions/ when the two folders carry the same name.
function folderSlug(path) {
  const base = String(path || "").split(/[\\/]/).filter(Boolean).pop() || "";
  const out = base.replace(/[^A-Za-z0-9_-]/g, "-").slice(0, 64);
  return (out.replace(/-/g, "") ? out : "extension").toLowerCase();
}

const PAGES = {
  history: internalPage("history"),
  bookmarks: internalPage("bookmarks"),
  downloads: internalPage("downloads"),
  settings: internalPage("settings"),
};

function navItem(glyph, label, active, page) {
  const item = document.createElement("div");
  item.className = "nav-item" + (active ? " active" : "");
  const icon = document.createElement("span");
  icon.textContent = glyph;
  const text = document.createElement("span");
  text.textContent = t(label);
  item.append(icon, text);
  if (page) {
    item.addEventListener("click", () => {
      invoke("tab_navigate", { url: page }).catch(() =>
        invoke("tab_new", { url: page }).catch((error) => {
          const detail = (error && (error.message || error.code)) || String(error);
          toast(String(detail), true);
        }),
      );
    });
  }
  nav.append(item);
}

async function boot() {
  let settings = await invoke("settings_get").catch(() => null);
  setLanguage((settings && settings.language) || "en");
  setFeedbackText(t("Saved"), t("Could not save:"));
  document.title = t("Extensions");

  navItem("⟲", "History", false, PAGES.history);
  navItem("☆", "Bookmarks", false, PAGES.bookmarks);
  navItem("⧉", "Extensions", true, null);
  navItem("⇩", "Downloads", false, PAGES.downloads);
  navItem("⚙", "Settings", false, PAGES.settings);

  const head = document.createElement("h2");
  head.textContent = t("Extensions");
  main.append(head);

  // The Gecko view's own extensions: unpacked directories its runtime loads. Only Windows has
  // a view, so nothing is built anywhere else.
  const geckoHost = document.createElement("div");
  main.append(geckoHost);
  const geckoWords = {
    loaded: "Loaded",
    inactive: "Loaded but not running",
    failed: "Could not load",
    missing: "Folder not found",
    pending: "Loads when the view opens",
  };
  const chromeWords = {
    loaded: "Loaded",
    off: "Off",
    skipped: "Skipped",
    unsupported: "Unsupported",
    error: "Error",
  };

  const paintGecko = async () => {
    const [rawInfo, list, chromeList] = await Promise.all([
      invoke("app_info").catch(() => null),
      invoke("gecko_extension_list").catch(() => []),
      invoke("ext_list").catch(() => []),
    ]);
    const info = rawInfo || {};
    if (info.os !== "windows") return;
    const chromeByKey = new Map();
    for (const one of chromeList || []) chromeByKey.set(String(one.key || "").toLowerCase(), one);

    const geckoHead = document.createElement("h2");
    geckoHead.textContent = t("Gecko view");
    geckoHead.style.margin = "18px 0 10px";

    const card = document.createElement("div");
    card.className = "card";
    card.style.maxWidth = "720px";
    card.style.marginBottom = "18px";

    const note = document.createElement("div");
    note.className = "card-note";
    note.textContent = t(
      "Firefox builds go in gecko-extensions/ next to crx/, or can be added unpacked; they load when the view opens, and one added while it is open loads at once. A folder of the same name in crx/ is the Chrome build of the same extension for WebView2.",
    );
    card.append(note);

    if (!list.length) {
      const empty = document.createElement("div");
      empty.className = "empty";
      empty.textContent = t("No extensions for the Gecko view yet.");
      card.append(empty);
    }

    for (const item of list) {
      const line = document.createElement("div");
      line.className = "entry gecko-ext";
      // What the runtime said about a failure is as long as it likes: it gets a line of its own.
      if (item.error) line.classList.add("has-error");

      const name = document.createElement("span");
      name.className = "title";
      name.textContent = item.version ? item.name + " " + item.version : item.name;

      const where = document.createElement("span");
      where.className = "host";
      where.textContent = item.path;

      const state = document.createElement("span");
      state.className = "card-note";
      // What the runtime said is its own words and stays in them; the part that is ours is
      // translated.
      state.textContent = item.error
        ? t(geckoWords[item.state] || item.state) + ": " + item.error
        : t(geckoWords[item.state] || item.state);

      const remove = document.createElement("button");
      remove.className = "button";
      remove.textContent = t("Remove");
      remove.title = t(
        "Removes it from the list; a view that is open keeps it until it is opened again",
      );
      remove.addEventListener("click", async () => {
        await invoke("gecko_extension_remove", { path: item.path });
        await paintGecko();
      });

      // The Chrome build of the same extension, if its folder in crx/ has the same name.
      const mate = chromeByKey.get(folderSlug(item.path));
      const pair = document.createElement("span");
      pair.className = "card-note gecko-pair";
      pair.textContent =
        t("WebView2") +
        ": " +
        (mate ? t(chromeWords[mate.status] || mate.status) : t("Not installed"));

      line.append(name, where, state, pair);
      // A folder in gecko-extensions/ is dropped by deleting it, not by this button.
      if (!item.from_drop) line.append(remove);
      card.append(line);
    }

    const actions = document.createElement("div");
    actions.className = "card-actions";
    const add = document.createElement("button");
    add.className = "button gecko-ext-add";
    add.textContent = t("Add unpacked extension");
    add.addEventListener("click", async () => {
      // Nothing is added when the folder dialog is cancelled, so there is nothing to paint.
      const added = await invoke("gecko_extension_add");
      if (added) await paintGecko();
    });
    actions.append(add);
    card.append(actions);

    geckoHost.replaceChildren(geckoHead, card);
  };

  await paintGecko();

  const restartBar = document.createElement("div");
  restartBar.className = "toolbar";
  restartBar.hidden = true;
  const restartHint = document.createElement("span");
  restartHint.className = "card-note";
  restartHint.textContent = t("Restart to apply");
  const restart = document.createElement("button");
  restart.className = "button";
  restart.textContent = t("Restart now");
  restart.addEventListener("click", () => acts("app_restart"));
  restartBar.append(restartHint, restart);
  main.append(restartBar);

  // Shown when the engine has no extension API (WebKitGTK on Linux): the cards below still
  // list what is installed, and this says plainly why nothing on them is running.
  const engineBar = document.createElement("div");
  engineBar.className = "card";
  engineBar.hidden = true;
  engineBar.style.maxWidth = "720px";
  engineBar.style.marginBottom = "18px";
  const engineNote = document.createElement("div");
  engineNote.className = "card-note";
  engineNote.textContent = t(
    "Extensions load only in the WebView2 engine on Windows. This Linux build runs on WebKitGTK, which cannot load Chrome extensions, so extensions below are listed but not running.",
  );
  engineBar.append(engineNote);
  main.append(engineBar);

  const liveHost = document.createElement("div");
  const grid = document.createElement("div");
  grid.className = "grid";
  main.append(liveHost, grid);

  const paintLive = (live) => {
    liveHost.replaceChildren();
    if (!live.length) return;
    const liveHead = document.createElement("h2");
    liveHead.textContent = t("Loaded by the browser");
    liveHead.style.margin = "0 0 10px";
    const liveNote = document.createElement("div");
    liveNote.className = "card-note";
    liveNote.style.margin = "0 0 8px";
    liveNote.textContent = t(
      "What the browser actually loaded, built into it included; the switches are on the cards below",
    );

    const liveCard = document.createElement("div");
    liveCard.className = "card";
    liveCard.style.maxWidth = "720px";
    liveCard.style.marginBottom = "18px";

    for (const item of live) {
      const line = document.createElement("div");
      line.className = "entry";
      const name = document.createElement("span");
      name.className = "title";
      name.textContent = item.name || item.id;
      const id = document.createElement("span");
      id.className = "host";
      id.textContent = item.id;

      const state = document.createElement("span");
      state.className = "card-note";
      state.textContent = item.enabled ? t("Enabled") : t("Disabled");

      line.append(name, id, state);
      liveCard.append(line);
    }
    liveHost.append(liveHead, liveNote, liveCard);
  };

  /// Set before the first await so an older paint that resolves after a newer one is dropped
  /// instead of putting a stale list back on screen.
  let paintSeq = 0;

  const paint = async () => {
    const seq = ++paintSeq;
    const [latest, live, list, geckoList, info] = await Promise.all([
      invoke("settings_get").catch(() => null),
      invoke("extension_live_list").catch(() => []),
      invoke("ext_list").catch(() => []),
      invoke("gecko_extension_list").catch(() => []),
      invoke("app_info").catch(() => null),
    ]);
    if (seq !== paintSeq) return;
    if (latest) settings = latest;
    paintLive(live || []);
    grid.replaceChildren();
    const geckoByKey = new Map();
    for (const one of geckoList || []) geckoByKey.set(folderSlug(one.path), one);

    const loaded = (list || []).filter(
      (ext) =>
        ext.status === "loaded" || ext.status === "off" || ext.status === "unsupported",
    );
    engineBar.hidden = !loaded.some((ext) => ext.status === "unsupported");

    if (!loaded.length) {
      const empty = document.createElement("div");
      empty.className = "empty";
      empty.textContent = t("No extensions loaded.");
      grid.append(empty);
      return;
    }

    const hidden = new Set((settings && settings.hidden_extensions) || []);
    const disabledList = (settings && settings.disabled_extensions) || [];

    for (const ext of loaded) {
      const unsupported = ext.status === "unsupported";
      const card = document.createElement("div");
      card.className = "card";
      const note2 = document.createElement("div");
      note2.className = "card-note";
      note2.textContent = "";

      const top = document.createElement("div");
      top.className = "card-head";
      if (ext.icon) {
        const img = document.createElement("img");
        img.src = ext.icon;
        img.alt = "";
        top.append(img);
      }
      const title = document.createElement("div");
      title.className = "card-title";
      title.textContent = ext.version ? ext.name + " " + ext.version : ext.name;
      top.append(title);
      card.append(top);

      const note = document.createElement("div");
      note.className = "card-note";
      note.textContent = ext.description || t("No description");
      card.append(note);

      const meta = document.createElement("div");
      meta.className = "card-note";
      meta.textContent = "MV" + ext.manifest_version + " · " + ext.dir;
      card.append(meta);

      // The Firefox build of the same extension for the Gecko view, paired by folder name.
      if (info && info.os === "windows") {
        const mate = geckoByKey.get(String(ext.key || "").toLowerCase());
        const pair = document.createElement("div");
        pair.className = "card-note gecko-pair";
        pair.textContent =
          t("Gecko view") +
          ": " +
          (mate
            ? t(geckoWords[mate.state] || mate.state) + (mate.error ? ": " + mate.error : "")
            : t("Not installed"));
        card.append(pair);
      }

      if (ext.permissions && ext.permissions.length) {
        const perms = document.createElement("div");
        perms.className = "card-note";
        perms.textContent = t("Permissions") + ": " + ext.permissions.slice(0, 6).join(", ");
        card.append(perms);
      }

      if (unsupported) {
        const blocked = document.createElement("div");
        blocked.className = "card-note";
        blocked.textContent = t("Not supported by this engine");
        card.append(blocked);
      }

      const actions = document.createElement("div");
      actions.className = "card-actions";

      const folder = document.createElement("button");
      folder.className = "button";
      folder.textContent = t("Open folder");
      folder.addEventListener("click", () => acts("open_dir", { which: "extensions" }));
      actions.append(folder);

      const spacer = document.createElement("div");
      spacer.className = "spacer";
      actions.append(spacer);

      const bar = document.createElement("button");
      bar.className = "button";
      // Keyed on the copy name, with the display name still accepted for a list an older build
      // wrote: two extensions may share a display name, and storing that made hiding one hide
      // both - the same fault the disabled list had.
      const myKeys = [ext.key, ext.name].filter(Boolean);
      const isHidden = () => myKeys.some((one) => hidden.has(one));
      const syncBar = () => {
        bar.textContent = isHidden() ? t("Show in the toolbar") : t("Hide from the toolbar");
      };
      syncBar();
      bar.addEventListener("click", async () => {
        const next = new Set(hidden);
        if (isHidden()) for (const one of myKeys) next.delete(one);
        else next.add(ext.key || ext.name);
        const saved = await invoke("settings_set", { patch: { hidden_extensions: [...next] } });
        if (!saved) return;
        // `hidden` is what isHidden() reads; without storing the new set here the label
        // never flipped and a second click repeated the first one.
        hidden.clear();
        for (const one of next) hidden.add(one);
        syncBar();
      });
      if (!unsupported) actions.append(bar);

      // The list stores the copy key for entries this build wrote and the display name for
      // older ones; matching only the name showed a switched-off extension as enabled.
      const enabledNow = !(disabledList || []).some((entry) => myKeys.includes(entry));
      const toggle = document.createElement("button");
      toggle.className = "switch";
      toggle.setAttribute("role", "switch");
      toggle.setAttribute("aria-checked", String(enabledNow));
      toggle.title = unsupported ? t("Not supported by this engine") : t("Enabled");
      if (unsupported) {
        // No engine support means no switch: a click would only promise a reload on the next
        // start for an extension WebKitGTK will never run.
        toggle.disabled = true;
      } else {
        toggle.addEventListener("click", async () => {
          const on = toggle.getAttribute("aria-checked") === "true";
          toggle.disabled = true;
          // withFeedback turns a failed write into a resolved undefined, so a .catch here
          // never ran: the switch flipped and claimed success while the toast said it failed.
          // A successful extension_set answers null, which is not undefined.
          const result = await invoke("extension_set", {
            name: ext.name,
            enabled: !on,
            dir: ext.dir,
          });
          const done = result !== undefined;
          toggle.disabled = false;
          if (!done) {
            note2.textContent = t("Could not save:");
            return;
          }
          toggle.setAttribute("aria-checked", String(!on));
          note2.textContent = on ? t("Off after a restart") : t("On after a restart");
          // The bar starts hidden and nothing else turned it on, so the button that restarts
          // the browser to apply the switch was never reachable from this page.
          restartBar.hidden = false;
        });
      }
      actions.append(toggle);

      card.append(note2, actions);
      grid.append(card);
    }
  };

  await paint();
  // The page is a tab of its own: a switch flipped in the overlay panel or on the settings
  // page left it showing the state it was opened with.
  const refresh = () => paint().catch(() => {});
  await listen("settings:changed", refresh).catch(() => {});
  await listen("ext:changed", refresh).catch(() => {});
  // The host reports every change of its page, so only what it says about the extensions
  // repaints the list; the address and title of a page loading are none of this list's
  // business.
  let geckoSeen = "";
  await listen("gecko-state", (event) => {
    const status = (event && event.payload) || {};
    const seen = JSON.stringify([status.extensions || [], status.extensionErrors || []]);
    if (seen === geckoSeen) return;
    geckoSeen = seen;
    paintGecko().catch(() => {});
    paint().catch(() => {});
  }).catch(() => {});
  await listen("gecko:changed", () => {
    paintGecko().catch(() => {});
    paint().catch(() => {});
  }).catch(() => {});
  // A tab that is not on screen is frozen after a few seconds, so what the host said while it
  // was away is not there to act on: the list is painted again when its tab is selected again.
  const own = window.__TAURI_INTERNALS__?.metadata?.currentWebview?.label || "";
  let onScreen = true;
  await listen("tabs:changed", (event) => {
    const selected = (event && event.payload && event.payload.selected) || "";
    const now = selected === own;
    if (now && !onScreen) paintGecko().catch(() => {});
    onScreen = now;
  }).catch(() => {});
}

boot();
