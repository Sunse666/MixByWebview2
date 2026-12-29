// The key table the app answers by, and the two things built on it: the combination a key
// event spells, and the combinations that are bound for a given set of settings.
//
// The backend owns the same table (`tabs::DEFAULT_COMBOS`) and is where a combination is
// turned into an action, from the settings, so this file never says what a key does. It
// exists so that a page can tell whether a key is one the app answers to at all - the strip
// used to carry a table of its own, which had never heard of a rebinding - and so that the
// settings page and the chrome page agree with the backend about what exists.
// `scripts/check-shortcuts.mjs` checks all three agree, the spelling of a combo included.

/** Every default, in the backend's order: [combo, action]. */
export const DEFAULT_COMBOS = [
  ["escape", "close_overlay"],
  ["f5", "reload"],
  ["f11", "fullscreen"],
  ["f12", "devtools"],
  ["ctrl+t", "new_tab"],
  ["ctrl+shift+t", "reopen_tab"],
  ["ctrl+w", "close_tab"],
  ["ctrl+l", "focus_url"],
  ["ctrl+r", "reload"],
  ["ctrl+tab", "next_tab"],
  ["ctrl+shift+tab", "prev_tab"],
  ["ctrl+=", "zoom_in"],
  ["ctrl+-", "zoom_out"],
  ["ctrl+0", "zoom_reset"],
  ["ctrl+p", "print"],
  ["ctrl+shift+p", "palette"],
  ["ctrl+shift+a", "tab_search"],
  ["ctrl+shift+g", "group_tab"],
  ["ctrl+f", "find"],
  ["ctrl+j", "downloads"],
  ["ctrl+d", "bookmark"],
  ["ctrl+n", "new_window"],
  ["ctrl+shift+n", "new_incognito"],
];

/** The actions a reader can rebind, in the order the settings page lists them. */
export const SHORTCUT_ACTIONS = {
  new_tab: "New tab",
  close_tab: "Close tab",
  reopen_tab: "Reopen tab",
  next_tab: "Next tab",
  prev_tab: "Previous tab",
  focus_url: "Focus address bar",
  reload: "Reload",
  fullscreen: "Fullscreen",
  zoom_in: "Zoom in",
  zoom_out: "Zoom out",
  zoom_reset: "Reset zoom",
  downloads: "Downloads",
  bookmark: "Bookmark this page",
  devtools: "Dev tools",
  tab_search: "Search open tabs",
  group_tab: "Group or ungroup this tab",
};

/** What each rebindable action answers to until the reader changes it. */
export const SHORTCUT_DEFAULTS = {
  new_tab: "ctrl+t",
  close_tab: "ctrl+w",
  reopen_tab: "ctrl+shift+t",
  next_tab: "ctrl+tab",
  prev_tab: "ctrl+shift+tab",
  focus_url: "ctrl+l",
  reload: "ctrl+r",
  fullscreen: "f11",
  zoom_in: "ctrl+=",
  zoom_out: "ctrl+-",
  zoom_reset: "ctrl+0",
  downloads: "ctrl+j",
  bookmark: "ctrl+d",
  devtools: "f12",
  tab_search: "ctrl+shift+a",
  group_tab: "ctrl+shift+g",
};

/**
 * The combination a key event spells, in the spelling the table uses.
 *
 * The same function as `comboOf` in the injected forwarder: the strip and a site have to
 * spell a combination the same way, or one of them misses every row of the table.
 */
export function comboOf(event) {
  let key = event.key.toLowerCase();
  let shift = event.shiftKey;
  // Ctrl+Shift+= arrives as "+": it is the zoom key on every keyboard, so it is spelled the
  // way the settings page spells it.
  if (key === "+") {
    key = "=";
    shift = false;
  }
  if (key === " ") key = "space";
  const parts = [];
  if (event.ctrlKey || event.metaKey) parts.push("ctrl");
  if (event.altKey) parts.push("alt");
  if (shift) parts.push("shift");
  parts.push(key);
  return parts.join("+");
}

/**
 * The combinations that are bound for these settings: the reader's own choices, then every
 * default whose action was not rebound and whose combination nobody claimed.
 *
 * `settings.shortcuts` maps an action to a combination. An action listed there answers to
 * its new combination only, so one saved with an empty combination answers to nothing.
 */
export function boundCombos(settings) {
  const overrides = (settings && settings.shortcuts) || {};
  const combos = Object.values(overrides).filter(Boolean);
  for (const [combo, action] of DEFAULT_COMBOS) {
    if (action in overrides || combos.includes(combo)) continue;
    combos.push(combo);
  }
  return combos;
}
