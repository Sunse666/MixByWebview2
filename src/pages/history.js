import { setLanguage, t } from "../i18n.js";
import { toast, withFeedback, setFeedbackText } from "./feedback.js";

const invoke = withFeedback(window.__TAURI__.core.invoke);

const nav = document.getElementById("nav");
const main = document.getElementById("main");

const PAGES = {
  bookmarks: "http://tauri.localhost/pages/bookmarks.html",
  extensions: "http://tauri.localhost/pages/extensions.html",
  downloads: "http://tauri.localhost/pages/downloads.html",
  settings: "http://tauri.localhost/pages/settings.html",
};

let visits = [];
const selection = new Set();
const tombstones = new Set();

function keyOf(visit) {
  return visit.url + "|" + visit.at;
}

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

function dayLabel(at) {
  const date = new Date(at * 1000);
  return date.toDateString() === new Date().toDateString()
    ? t("Today") + " - " + date.toLocaleDateString()
    : date.toLocaleDateString();
}

function hostOf(url) {
  try {
    return new URL(url).host || url;
  } catch (error) {
    return url;
  }
}

function initialOf(url) {
  const host = hostOf(url).replace(/^www\./, "");
  return (host[0] || "?").toUpperCase();
}

function matches(visit, needle) {
  return (
    !needle ||
    visit.url.toLowerCase().includes(needle) ||
    (visit.title || "").toLowerCase().includes(needle)
  );
}

const PAGE_GLYPHS = {
  "pages/history.html": "⟲",
  "pages/bookmarks.html": "☆",
  "pages/extensions.html": "⧉",
  "pages/settings.html": "⚙",
  "pages/newtab.html": "+",
};

function iconFor(visit) {
  const holder = document.createElement("span");
  holder.className = "fav";

  const internal = Object.keys(PAGE_GLYPHS).find((page) => visit.url.includes(page));
  if (internal) {
    holder.textContent = PAGE_GLYPHS[internal];
    holder.classList.add("glyph");
    return holder;
  }

  if (visit.icon) {
    const img = document.createElement("img");
    img.src = visit.icon;
    img.alt = "";
    img.addEventListener("error", () => {
      holder.replaceChildren(document.createTextNode(initialOf(visit.url)));
      holder.classList.add("glyph");
    });
    holder.append(img);
    return holder;
  }

  holder.textContent = initialOf(visit.url);
  holder.classList.add("glyph");
  return holder;
}

function rowFor(visit, repaint) {
  const row = document.createElement("div");
  row.className = "entry";

  const box = document.createElement("input");
  box.type = "checkbox";
  box.className = "pick";
  box.checked = selection.has(keyOf(visit));
  box.addEventListener("change", () => {
    if (box.checked) selection.add(keyOf(visit));
    else selection.delete(keyOf(visit));
    repaint();
  });

  const time = document.createElement("span");
  time.className = "time";
  time.textContent = new Date(visit.at * 1000).toLocaleTimeString([], {
    hour: "2-digit",
    minute: "2-digit",
  });

  const title = document.createElement("span");
  title.className = "title";
  title.textContent = visit.title || visit.url;

  const host = document.createElement("span");
  host.className = "host";
  host.textContent = hostOf(visit.url);

  const remove = document.createElement("button");
  remove.className = "remove";
  remove.textContent = "✕";
  remove.title = t("Remove");


  row.dataset.url = visit.url;
  row.dataset.at = String(visit.at);
  remove.dataset.action = "remove";
  row.append(box, iconFor(visit), time, title, host, remove);
  row.addEventListener("click", (event) => {
    if (event.target === box || event.target === remove) return;
    invoke("tab_navigate", { url: visit.url }).catch((error) => {
      const detail = (error && (error.message || error.code)) || String(error);
      toast(String(detail), true);
    });
  });
  return row;
}

function groupRows(rows, repaint) {
  const holder = document.createElement("div");
  let current = null;
  let bucket = null;

  for (const visit of rows) {
    const label = dayLabel(visit.at);
    if (label !== current) {
      current = label;
      const day = document.createElement("div");
      day.className = "day";
      const head = document.createElement("h3");
      head.textContent = label;
      bucket = document.createElement("div");
      day.append(head, bucket);
      holder.append(day);
    }
    bucket.append(rowFor(visit, repaint));
  }

  return holder;
}

async function boot() {
  const settings = await invoke("settings_get").catch(() => null);
  setLanguage((settings && settings.language) || "en");
  setFeedbackText(t("Saved"), t("Could not save:"));
  document.title = t("History");

  navItem("⟲", "History", true, null);
  navItem("☆", "Bookmarks", false, PAGES.bookmarks);
  navItem("⧉", "Extensions", false, PAGES.extensions);
  navItem("⇩", "Downloads", false, PAGES.downloads);
  navItem("⚙", "Settings", false, PAGES.settings);

  const head = document.createElement("h2");
  head.textContent = t("History");
  main.append(head);

  const bar = document.createElement("div");
  bar.className = "toolbar";
  const search = document.createElement("input");
  search.placeholder = t("Search history");
  const clearAll = document.createElement("button");
  clearAll.className = "button";
  clearAll.textContent = t("Clear browsing data");
  bar.append(search, clearAll);

  const actions = document.createElement("div");
  actions.className = "toolbar";
  actions.style.marginTop = "-6px";
  const selectAll = document.createElement("button");
  selectAll.className = "button";
  selectAll.textContent = t("Select all");
  const removeSelected = document.createElement("button");
  removeSelected.className = "button";
  removeSelected.disabled = true;
  removeSelected.textContent = t("Delete selected");
  actions.append(selectAll, removeSelected);

  const sites = document.createElement("div");
  sites.className = "toolbar";
  sites.id = "sites";

  const datalist = document.createElement("datalist");
  datalist.id = "history-suggest";
  search.setAttribute("list", "history-suggest");

  const list = document.createElement("div");
  // "Load more" sits under the list and is only drawn while there is more to fetch: the file
  // holds up to 5000 visits and this page reads them a page at a time, because drawing five
  // thousand rows at once is what made the page slow to open in the first place.
  const more = document.createElement("button");
  more.className = "button";
  more.textContent = t("Load more");
  more.hidden = true;
  main.append(bar, sites, datalist, actions, list, more);

  let siteFilter = "";
  /// How many visits have been read from the backend so far.
  let loaded = 0;
  /// How many are recorded, as of the last time it was asked.
  let total = 0;
  const PAGE = 500;

  const hasMore = () => loaded < total;

  const visible = () => {
    const needle = search.value.trim().toLowerCase();
    return visits
      .filter((visit) => matches(visit, needle))
      .filter((visit) => !siteFilter || hostOf(visit.url) === siteFilter);
  };

  const paintSites = () => {
    const counts = new Map();
    for (const visit of visits) {
      const host = hostOf(visit.url);
      if (!host || host.startsWith("tauri.localhost")) continue;
      // By how often the site is visited, not by how many of its pages were recorded: the
      // number beside a chip is meant to say "you go here a lot", and a dozen one-off pages
      // on a site is not the same thing as opening the same page a dozen times.
      counts.set(host, (counts.get(host) || 0) + (visit.visits || 1));
    }
    const top = [...counts.entries()].sort((a, b) => b[1] - a[1]).slice(0, 8);

    sites.replaceChildren();
    if (!top.length) return;

    const chip = (label, value) => {
      const button = document.createElement("button");
      button.className = "button";
      button.textContent = label;
      if (value === siteFilter) button.style.borderColor = "var(--accent)";
      button.addEventListener("click", () => {
        siteFilter = siteFilter === value ? "" : value;
        paintSites();
        paint();
      });
      return button;
    };

    sites.append(chip(t("All sites"), ""));
    for (const [host, count] of top) sites.append(chip(host + " (" + count + ")", host));
  };

  const paintSuggestions = () => {
    const seen = new Set();
    datalist.replaceChildren(
      ...visits
        .filter((visit) => {
          const key = (visit.title || visit.url).toLowerCase();
          if (seen.has(key)) return false;
          seen.add(key);
          return true;
        })
        .slice(0, 30)
        .map((visit) => {
          const option = document.createElement("option");
          option.value = visit.title || visit.url;
          return option;
        }),
    );
  };

  const paint = () => {
    list.replaceChildren();
    removeSelected.disabled = selection.size === 0;
    removeSelected.textContent =
      selection.size > 0
        ? t("Delete selected") + " (" + selection.size + ")"
        : t("Delete selected");

    const rows = visible();
    more.hidden = !hasMore();
    if (!rows.length) {
      const empty = document.createElement("div");
      empty.className = "empty";
      // A search or a site chip that hides every recorded visit is not an empty history.
      const filtered = Boolean(search.value.trim()) || Boolean(siteFilter);
      empty.textContent = filtered ? t("No matches") : t("Nothing recorded yet.");
      list.append(empty);
      return;
    }
    list.append(groupRows(rows, paint));
  };

  more.addEventListener("click", async () => {
    more.disabled = true;
    // A read that failed is not an empty page: treating it as one hid the button for good.
    const next = await invoke("history_list", { limit: PAGE, offset: loaded }).catch(() => null);
    if (!next) {
      more.disabled = false;
      return;
    }
    const fresh = next.filter((visit) => !tombstones.has(keyOf(visit)));
    visits = visits.concat(fresh);
    loaded += next.length;
    // A backend that answered with nothing is the authority on there being no more, even if
    // the count said otherwise: a record can be removed between the two calls.
    if (!next.length) total = loaded;
    more.disabled = false;
    paintSuggestions();
    paintSites();
    paint();
  });

  list.addEventListener("click", async (event) => {
    const button = event.target.closest("[data-action='remove']");
    if (!button) return;
    event.stopPropagation();
    event.preventDefault();

    const row = button.closest(".entry");
    if (!row) return;
    const key = (row.dataset.url || "") + "|" + (row.dataset.at || "0");

    tombstones.add(key);

    // Only the row whose cross was clicked: building this from `selection` deleted every
    // other selected visit too while the list only removed the one row.
    const entries = [[row.dataset.url || "", Number(row.dataset.at || "0")]];
    const removed = await invoke("history_remove", { entries });
    if (removed === undefined) {
      // The failure is already on screen; leave the row where it is so it matches the file.
      tombstones.delete(key);
      return;
    }
    selection.delete(key);
    visits = visits.filter((item) => keyOf(item) !== key);
    paintSuggestions();
    paintSites();
    paint();
  });



  search.addEventListener("input", paint);

  selectAll.addEventListener("click", () => {
    const rows = visible();
    const allSelected = rows.length > 0 && rows.every((visit) => selection.has(keyOf(visit)));
    for (const visit of rows) {
      if (allSelected) selection.delete(keyOf(visit));
      else selection.add(keyOf(visit));
    }
    paint();
  });

  removeSelected.addEventListener("click", async () => {
    const entries = visits
      .filter((visit) => selection.has(keyOf(visit)))
      .map((visit) => [visit.url, visit.at]);
    if (!entries.length) return;
    for (const item of selection) tombstones.add(item);
    const removed = await invoke("history_remove", { entries });
    if (removed === undefined) {
      for (const item of selection) tombstones.delete(item);
      return;
    }
    visits = visits.filter((visit) => !selection.has(keyOf(visit)));
    selection.clear();
    paintSuggestions();
    paintSites();
    paint();
  });

  clearAll.addEventListener("click", async () => {
    // history_clear is not one of the writes withFeedback reports, so a failed clear has to
    // be said here; it used to empty the page and leave the file untouched.
    const cleared = await invoke("history_clear").then(
      () => true,
      (reason) => reason,
    );
    if (cleared !== true) {
      const detail = (cleared && (cleared.message || cleared.code)) || cleared;
      toast(String(detail || t("Could not clear:")), true);
      return;
    }
    visits = [];
    selection.clear();
    // A chip left active after the clear would keep filtering the next visits with no chip
    // on screen to turn it off.
    siteFilter = "";
    // Otherwise "Load more" stays up until the next poll compares the old count with the
    // empty list.
    loaded = 0;
    total = 0;
    paintSuggestions();
    paintSites();
    paint();
  });

  const reload = async () => {
    // Everything read so far is re-fetched, not just the first page: a visit recorded now
    // goes to the front of the list, so a refresh that only read 500 rows would drop the
    // ones the reader had paged in and put the list back to one screen.
    const want = Math.max(PAGE, loaded);
    const listed = await invoke("history_list", { limit: want }).catch(() => null);
    // A poll that could not read the file leaves the rows on screen alone instead of
    // emptying the page until the next one.
    if (!listed) return;
    const fresh = listed.filter((visit) => !tombstones.has(keyOf(visit)));
    const count = await invoke("history_count").catch(() => null);
    total = typeof count === "number" ? count : fresh.length;
    const same =
      fresh.length === visits.length &&
      fresh.every((visit, index) => keyOf(visit) === keyOf(visits[index]));
    if (same) {
      // The rows are the same; the count may not be, and the button follows the count.
      more.hidden = !hasMore();
      return;
    }
    visits = fresh;
    loaded = fresh.length;
    // A visit removed elsewhere must not stay selected here: the button would count a row
    // that is no longer on screen and send a removal for it again.
    const present = new Set(fresh.map(keyOf));
    for (const key of [...selection]) {
      if (!present.has(key)) selection.delete(key);
    }
    paintSuggestions();
    paintSites();
    paint();
  };

  await reload();







  setInterval(reload, 1500);
  window.addEventListener("focus", reload);
}

boot();