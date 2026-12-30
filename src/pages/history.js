import { setLanguage, t } from "../i18n.js";
import { toast, withFeedback, setFeedbackText } from "./feedback.js";
import { internalPage, isAppUrl } from "../address.js";

const invoke = withFeedback(window.__TAURI__.core.invoke);

const nav = document.getElementById("nav");
const main = document.getElementById("main");

const PAGES = {
  bookmarks: internalPage("bookmarks"),
  extensions: internalPage("extensions"),
  downloads: internalPage("downloads"),
  settings: internalPage("settings"),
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
  // "Load more" sits under the list and is only drawn while there are more matching rows:
  // the whole history is read so search, the site chips and "Select all" see all of it, but
  // only one page of rows is drawn at a time, because building five thousand rows at once is
  // what made the page slow to open in the first place.
  const more = document.createElement("button");
  more.className = "button";
  more.textContent = t("Load more");
  more.hidden = true;
  main.append(bar, sites, datalist, actions, list, more);

  let siteFilter = "";
  const PAGE = 500;
  /// How many matching rows are on screen. Every visit is kept in memory, but the list is
  /// drawn a page at a time.
  let shownRows = PAGE;
  /// The text the list on screen was drawn for. Everything reads this rather than the
  /// field, so "Select all" and the rows can never disagree about which rows there are.
  let query = "";

  const visible = () => {
    const needle = query;
    return visits
      .filter((visit) => matches(visit, needle))
      .filter((visit) => !siteFilter || hostOf(visit.url) === siteFilter);
  };

  const paintSites = () => {
    const counts = new Map();
    for (const visit of visits) {
      const host = hostOf(visit.url);
      if (!host || isAppUrl(visit.url)) continue;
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
        shownRows = PAGE;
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
    more.hidden = rows.length <= shownRows;
    if (!rows.length) {
      const empty = document.createElement("div");
      empty.className = "empty";
      // A search or a site chip that hides every recorded visit is not an empty history.
      const filtered = Boolean(query) || Boolean(siteFilter);
      empty.textContent = filtered ? t("No matches") : t("Nothing recorded yet.");
      list.append(empty);
      return;
    }
    list.append(groupRows(rows.slice(0, shownRows), paint));
  };

  more.addEventListener("click", () => {
    // Every visit is already in memory; this only draws the next page of rows.
    shownRows += PAGE;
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



  // A search redraws up to five hundred rows, and typing is one input event per keystroke:
  // every keystroke but the last drew a list that the next one threw away, and the field
  // lagged behind the letters in it. The list is drawn once the typing pauses.
  let searchTimer = null;
  search.addEventListener("input", () => {
    clearTimeout(searchTimer);
    searchTimer = setTimeout(() => {
      // A new query starts at the first page of matches: keeping the old count would skip the
      // top of a different result set.
      query = search.value.trim().toLowerCase();
      shownRows = PAGE;
      paint();
    }, 150);
  });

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
    // Clearing rewrites the whole file and takes a moment, and the button used to stay live
    // while it ran: a second press started a second clear over the first, and whichever
    // answered last decided what the page showed.
    if (clearAll.disabled) return;
    clearAll.disabled = true;
    try {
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
      shownRows = PAGE;
      paintSuggestions();
      paintSites();
      paint();
    } finally {
      clearAll.disabled = false;
    }
  });

  const reload = async () => {
    // The first page and the count are cheap and together say whether anything changed: a
    // new visit goes to the front, and a removal shows up in the count even when it happened
    // past the first page.
    const head = await invoke("history_list", { limit: PAGE, offset: 0 }).catch(() => null);
    // A poll that could not read the file leaves the rows on screen alone instead of
    // emptying the page until the next one.
    if (!head) return;
    const fresh = head.filter((visit) => !tombstones.has(keyOf(visit)));
    const count = await invoke("history_count").catch(() => null);
    // Without the count there is no way to know how much to read, so wait for the next poll
    // instead of replacing the whole list with a single page.
    if (typeof count !== "number") return;
    const sameHead =
      fresh.length === Math.min(visits.length, PAGE) &&
      fresh.every((visit, index) => keyOf(visit) === keyOf(visits[index]));
    if (sameHead && count === visits.length) return;
    // Something changed: read the whole history once, so search covers all of it.
    const all = await invoke("history_list", { limit: count, offset: 0 }).catch(() => null);
    if (!all) return;
    const whole = all.filter((visit) => !tombstones.has(keyOf(visit)));
    if (
      whole.length === visits.length &&
      whole.every((visit, index) => keyOf(visit) === keyOf(visits[index]))
    ) {
      return;
    }
    visits = whole;
    // A visit removed elsewhere must not stay selected here: the button would count a row
    // that is no longer present and send a removal for it again.
    const present = new Set(whole.map(keyOf));
    for (const key of [...selection]) {
      if (!present.has(key)) selection.delete(key);
    }
    paintSuggestions();
    paintSites();
    paint();
  };

  await reload();
  // Draws even when the reload found nothing: an empty history needs its message too.
  paint();







  setInterval(reload, 1500);
  window.addEventListener("focus", reload);
}

boot();