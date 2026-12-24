// Appearance: the palette, the toolbar, the tab strip, the sidebar and the page's type.
//
// One card, in the order a reader goes looking: what the window looks like, which buttons
// the strip carries, then how tabs and the sidebar behave, then the page itself. The order
// and the wording follow the browser this one imitates, because a person who has used that
// one should not have to learn a second vocabulary for the same five decisions.
import { t } from "../../../i18n.js";
import { toast } from "../../feedback.js";
import { row, switchEl, themePreview } from "../ui.js";
import { SIZE_PRESETS, MIN_SIZES, ZOOM_LEVELS, TOOLBAR_CHOICES, DEFAULT_TOOLBAR } from "../tables.js";

export function buildAppearance({ settings, invoke }) {
  const save = async (patch) => {
    const saved = await invoke("settings_set", { patch }).catch(() => undefined);
    return saved !== undefined;
  };

  /// A select over [value, label] pairs, handing the value to the caller.
  ///
  /// Three of these rows store a number while the option carries a string, and one edits a
  /// list rather than a key, so the write belongs to the row instead of being implied by a
  /// key name here.
  const choice = (options, selected, onChange) => {
    const select = document.createElement("select");
    select.className = "button";
    for (const [value, label] of options) {
      const option = document.createElement("option");
      option.value = String(value);
      option.textContent = t(label);
      if (String(selected) === String(value)) option.selected = true;
      select.append(option);
    }
    select.addEventListener("change", async () => {
      const ok = await Promise.resolve()
        .then(() => onChange(select.value))
        .catch(() => false);
      // A handler that writes one setting resolves to whether the write went through;
      // anything else (the rows that manage their own rollback) leaves the select alone.
      if (ok === false) select.value = String(selected);
    });
    return select;
  };

  /// A switch bound to one boolean setting.
  const switchRow = (label, key) =>
    row(
      label,
      "",
      switchEl(Boolean(settings[key]), async (on) => {
        const ok = await save({ [key]: on });
        if (ok) settings[key] = on;
        return ok;
      }),
    );

  /// An icon button, the kind a row uses to open something rather than to set a value.
  const iconButton = (glyph, title, onClick) => {
    const button = document.createElement("button");
    button.className = "button icon-button";
    button.textContent = glyph;
    button.title = t(title);
    button.addEventListener("click", onClick);
    return button;
  };

  // --- toolbar ------------------------------------------------------------
  // The list is the setting: a button that is on is in it, and the strip reads it in order.
  const toolbarIds = () =>
    Array.isArray(settings.toolbar) && settings.toolbar.length
      ? [...settings.toolbar]
      : [...DEFAULT_TOOLBAR];
  const saveToolbar = async (next) => {
    const previous = settings.toolbar;
    settings.toolbar = next;
    if (await save({ toolbar: next })) return true;
    settings.toolbar = previous;
    return false;
  };

  const resetToolbar = document.createElement("button");
  resetToolbar.className = "button";
  resetToolbar.textContent = t("Reset to defaults");
  resetToolbar.addEventListener("click", async () => {
    if (await saveToolbar([...DEFAULT_TOOLBAR])) syncToolbar();
  });

  // Where the bookmark button sits: the two ends of the strip. It is one entry in the list
  // above, so this only moves it to the front or to the back.
  const bookmarkPlace = choice(
    [
      ["left", "Show on the left"],
      ["right", "Show on the right"],
    ],
    toolbarIds()[0] === "bookmark" ? "left" : "right",
    async (value) => {
      const list = toolbarIds().filter((item) => item !== "bookmark");
      if (bookmarkBox.checked) {
        if (value === "left") list.unshift("bookmark");
        else list.push("bookmark");
      }
      if (!(await saveToolbar(list))) {
        bookmarkPlace.value = toolbarIds()[0] === "bookmark" ? "left" : "right";
      }
    },
  );

  // The bookmark button's own row: a tick means the button is in the strip at all, and the
  // select beside it says which end. A switch would read as "on/off" for the whole row,
  // which is why this one is the checkbox the browser uses - the select is the value.
  const bookmarkBox = document.createElement("input");
  bookmarkBox.type = "checkbox";
  bookmarkBox.checked = toolbarIds().includes("bookmark");
  bookmarkBox.addEventListener("change", async () => {
    const list = toolbarIds().filter((item) => item !== "bookmark");
    if (bookmarkBox.checked) {
      if (bookmarkPlace.value === "left") list.unshift("bookmark");
      else list.push("bookmark");
    }
    bookmarkPlace.disabled = !bookmarkBox.checked;
    if (!(await saveToolbar(list))) {
      bookmarkBox.checked = !bookmarkBox.checked;
      bookmarkPlace.disabled = !bookmarkBox.checked;
    }
  });
  bookmarkPlace.disabled = !bookmarkBox.checked;
  const bookmarkRow = document.createElement("div");
  bookmarkRow.className = "row-inline";
  bookmarkRow.append(bookmarkBox, bookmarkPlace);

  // --- tabs ---------------------------------------------------------------
  const searchPlace = choice(
    [
      ["right", "Show on the right"],
      ["left", "Show on the left"],
      ["center", "Show in the middle"],
    ],
    settings.tab_search_place || "right",
    (value) => save({ tab_search_place: value }),
  );

  // --- sidebar ------------------------------------------------------------
  const sideSelect = choice(
    [
      ["off", "Off"],
      ["left", "Show on the left"],
      ["right", "Show on the right"],
    ],
    settings.sidebar || "off",
    (value) => save({ sidebar: value }),
  );

  // Which panels the sidebar offers. The list is the setting and its order is the sidebar
  // tab order, so a reorder dragged there is kept; a panel switched back on goes to the
  // end. The last one on cannot be switched off: an empty list sanitizes back to all four,
  // so allowing it would quietly bring every panel back.
  const SIDEBAR_CHOICES = [
    ["bookmarks", "Bookmarks"],
    ["downloads", "Downloads"],
    ["history", "History"],
    ["tabs", "Tabs"],
  ];
  const sidebarViewIds = () => {
    const known = SIDEBAR_CHOICES.map(([id]) => id);
    const wanted = Array.isArray(settings.sidebar_views) ? settings.sidebar_views : [];
    const kept = [];
    for (const id of wanted) {
      if (known.includes(id) && !kept.includes(id)) kept.push(id);
    }
    return kept.length ? kept : known.slice();
  };
  const saveSidebarViews = async (next) => {
    const previous = settings.sidebar_views;
    settings.sidebar_views = next;
    if (await save({ sidebar_views: next })) return true;
    settings.sidebar_views = previous;
    return false;
  };
  const sidebarRows = SIDEBAR_CHOICES.map(([id, label]) =>
    row(
      label,
      "",
      switchEl(sidebarViewIds().includes(id), async (on) => {
        const list = sidebarViewIds().filter((item) => item !== id);
        if (on) list.push(id);
        else if (!list.length) {
          toast(t("Keep at least one sidebar panel on"), true);
          return false;
        }
        return saveSidebarViews(list);
      }),
    ),
  );

  // --- the page -----------------------------------------------------------
  const zoomSelect = choice(
    ZOOM_LEVELS.map((level) => [String(level), Math.round(level * 100) + "%"]),
    String(settings.default_zoom ?? 1),
    (value) => save({ default_zoom: Number(value) }),
  );

  const sizeSelect = choice(
    SIZE_PRESETS.map(([size, label]) => [
      String(size),
      size === 0 ? t(label) : `${t(label)} (${size}px)`,
    ]),
    String(settings.font_size ?? 0),
    (value) => save({ font_size: Number(value) }),
  );

  const minSizeSelect = choice(
    MIN_SIZES.map((size) => [String(size), size === 0 ? "Off" : `${size} px`]),
    String(settings.font_min_size ?? 0),
    (value) => save({ font_min_size: Number(value) }),
  );

  // The fonts live behind one row: a name typed into a field is a decision made once and
  // then forgotten, so the two inputs open under the row rather than sitting on the card.
  //
  // Each field is a text input over a `<datalist>`, not a `<select>`: the list of installed
  // families is long, a reader knows the name of the one they want, and a value that is not
  // installed still has to be accepted - a page can name a font the system does not have and
  // let the site's own stack decide. A select would rule both of those out.
  const fontPanel = document.createElement("div");
  fontPanel.className = "card-actions";
  fontPanel.hidden = true;

  /// A font field: free text, with the installed families offered as it is typed.
  ///
  /// `datalist` matches on a prefix of the value, so "Source" finds "Source Code Pro" while
  /// the field stays editable. The list is filled once, when the panel first opens.
  const fontField = (key, value, placeholder, listId) => {
    const input = document.createElement("input");
    input.className = "hex";
    input.style.width = "240px";
    input.placeholder = placeholder;
    input.value = value || "";
    let current = input.value;
    input.setAttribute("list", listId);
    input.addEventListener("change", async () => {
      const next = input.value.trim();
      if (!(await save({ [key]: next }))) {
        input.value = current;
        return;
      }
      current = next;
    });

    const list = document.createElement("datalist");
    list.id = listId;
    fontPanel.append(list);
    return { input, list };
  };

  const fontFieldOf = fontField("font_family", settings.font_family, "Microsoft YaHei", "font-list-family");
  const monoFieldOf = fontField("font_mono", settings.font_mono, "JetBrains Mono", "font-list-mono");

  fontPanel.append(
    row(t("Standard font"), t("Empty keeps the site font"), fontFieldOf.input),
    row(t("Monospace font"), t("Used for code blocks and text areas"), monoFieldOf.input),
  );

  // Filled on first open rather than at build: the list is a few hundred entries and most
  // visits to this page never touch the font rows.
  let fontsLoaded = false;
  const fillFonts = async () => {
    if (fontsLoaded) return;
    fontsLoaded = true;
    const families = await invoke("font_list").then(
      (list) => list || [],
      (error) => {
        // A failed read must not look like a machine with no fonts installed; the next open
        // of the panel tries again instead of staying empty for the life of the page.
        fontsLoaded = false;
        toast(t("Could not open:") + " " + String(error), true);
        return [];
      },
    );
    for (const { list } of [fontFieldOf, monoFieldOf]) {
      list.replaceChildren(
        ...families.map((family) => {
          const option = document.createElement("option");
          // The value is the family name, which is what goes into `font-family`. The label
          // is the same name plus its own language's name, when it has one, so a reader who
          // knows "微软雅黑" can find "Microsoft YaHei" by that name too.
          option.value = family.name;
          option.label = family.local && family.local !== family.name
            ? `${family.name} · ${family.local}`
            : family.name;
          return option;
        }),
      );
    }
  };

  const fontToggle = iconButton("\u203a", "Custom fonts", () => {
    fontPanel.hidden = !fontPanel.hidden;
    if (!fontPanel.hidden) fillFonts();
  });

  // --- the section --------------------------------------------------------
  const head = document.createElement("h2");
  head.textContent = t("Appearance");
  head.style.margin = "18px 0 10px";

  const card = document.createElement("div");
  card.className = "card";
  card.style.maxWidth = "720px";

  const modeSelect = choice(
    [
      ["dark", "Dark"],
      ["light", "Light"],
      ["system", "Follow system"],
    ],
    settings.theme_mode || "dark",
    async (value) => {
      if (!(await save({ theme_mode: value }))) return false;
      location.reload();
      return true;
    },
  );

  // `themePreview` opens the colour and radius editor in place of the buttons it is given,
  // and puts them back when the editor is finished or cancelled.
  const themeActions = document.createElement("div");
  themeActions.className = "card-actions";
  themeActions.append(themePreview());

  const toolbarActions = document.createElement("div");
  toolbarActions.className = "row-inline";
  toolbarActions.append(iconButton("\u270e", "Customize toolbar", () => {
    // The switches below the row are the editor; this only scrolls to them, which is what
    // the icon means in the browser this one imitates.
    card.querySelector('[data-toolbar-start="1"]')?.scrollIntoView({ block: "nearest" });
  }), resetToolbar);

  // Bookmark has its own row above (tick plus side), so it is left out of the switch list:
  // two controls for one entry drifted apart the moment either one was clicked.
  const toolbarSwitches = new Map();
  const toolbarRows = TOOLBAR_CHOICES.filter(([id]) => id !== "bookmark").map(([id, label]) => {
    const control = switchEl(toolbarIds().includes(id), async (on) => {
      const list = toolbarIds().filter((item) => item !== id);
      if (on) list.push(id);
      return saveToolbar(list);
    });
    toolbarSwitches.set(id, control);
    return row(label, "", control);
  });
  if (toolbarRows.length) toolbarRows[0].dataset.toolbarStart = "1";

  // Reset writes the default list, so the switches and the bookmark row are redrawn from
  // it instead of keeping what they showed before the click.
  const syncToolbar = () => {
    const list = toolbarIds();
    for (const [id, control] of toolbarSwitches) {
      control.setAttribute("aria-checked", String(list.includes(id)));
    }
    bookmarkBox.checked = list.includes("bookmark");
    bookmarkPlace.value = list[0] === "bookmark" ? "left" : "right";
    bookmarkPlace.disabled = !bookmarkBox.checked;
  };

  card.append(
    row(t("Theme"), t("Colours, corner radius and the interface font"), themeActions),
    row(t("Customize toolbar"), "", toolbarActions),
    row(t("Mode"), "", modeSelect),
    ...toolbarRows,
    row(t("Bookmark button"), "", bookmarkRow),
    switchRow("Show tab groups in the bookmarks bar", "groups_in_bookmarks"),
    switchRow("Pin a new group to the bookmarks bar", "group_auto_pin"),
    row(t("Tab search position"), "", searchPlace),
    row(t("Sidebar position"), "", sideSelect),
    row(t("Sidebar panels"), t("Which panels the sidebar offers"), null),
    ...sidebarRows,
    row(t("Tab hover preview"), t("Show a card when the pointer rests on a tab"), switchEl(Boolean(settings.tab_hover_preview), (on) => save({ tab_hover_preview: on }))),
    row(t("Show the tab preview image"), "", switchEl(Boolean(settings.live_thumbs), (on) => save({ live_thumbs: on }))),
    row(t("Show the tab's memory use"), "", switchEl(settings.thumb_show_memory !== false, (on) => save({ thumb_show_memory: on }))),
    row(t("Font size"), "", sizeSelect),
    row(t("Minimum font size"), t("Stops pages from rendering text smaller than this"), minSizeSelect),
    row(t("Custom fonts"), "", fontToggle),
    fontPanel,
    row(t("Page zoom"), "", zoomSelect),
    // The stylesheet is applied by the browser, not by this page, so the row only has to get
    // the reader to the file: `custom_css_open` writes a starter one if it does not exist and
    // reveals it in the file manager. The change applies to newly opened pages, which is what
    // the detail says rather than pretending it is live.
    row(
      t("Custom stylesheet"),
      t("Applies to every page; new pages pick it up, open ones need a reload"),
      (() => {
        const button = document.createElement("button");
        button.className = "button";
        button.textContent = t("Edit");
        button.addEventListener("click", async () => {
          // A refused open used to end up only in the tooltip, which looks like a click that
          // did nothing; the reason belongs in the toast the rest of the page uses.
          const path = await invoke("custom_css_open").then(
            (value) => value,
            (error) => {
              toast(t("Could not open:") + " " + String(error), true);
              return null;
            },
          );
          if (path) button.title = String(path);
        });
        return button;
      })(),
    ),
  );

  return [head, card];
}
