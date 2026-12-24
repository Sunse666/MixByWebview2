// Shared widgets for the settings page.
import { t } from "../../i18n.js";
import { toast } from "../feedback.js";

const { invoke } = window.__TAURI__.core;

export function navItem(nav, glyph, label, active, page) {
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

export function row(title, detail, control) {
  const line = document.createElement("div");
  line.className = "entry";
  const text = document.createElement("span");
  text.className = "title";
  text.textContent = t(title);
  if (detail) text.title = t(detail);
  line.append(text);
  if (control) line.append(control);
  return line;
}

export function toggle(on, onChange) {
  return switchEl(on, onChange);
}

/** Shared pill switch, so no row falls back to a bare checkbox. */
export function switchEl(checked, onChange) {
  const button = document.createElement("button");
  button.className = "switch";
  button.setAttribute("role", "switch");
  button.setAttribute("aria-checked", String(Boolean(checked)));
  button.addEventListener("click", async () => {
    const was = button.getAttribute("aria-checked") === "true";
    const next = !was;
    button.setAttribute("aria-checked", String(next));
    // A handler reports `false` when the write did not happen, and one that returns the
    // wrapped invoke's value gets `undefined` on failure (withFeedback swallows the error
    // after its toast). Either way the knob goes back instead of claiming a setting that
    // was never stored; every handler here resolves to a truthy value on success.
    const result = await Promise.resolve()
      .then(() => onChange(next))
      .catch(() => false);
    if (result === false || result === undefined) button.setAttribute("aria-checked", String(was));
  });
  return button;
}

export function themePreview() {
  const holder = document.createElement("div");
  holder.className = "card-actions";
  showThemeActions(holder);
  return holder;
}

/// The theme row's resting state: edit the colours, share the file, or paste one in.
function showThemeActions(holder) {
  holder.replaceChildren(editButton(holder), exportButton(), importButton(holder));
}

export function editButton(holder) {
  const edit = document.createElement("button");
  edit.className = "button";
  edit.textContent = t("Edit");
  edit.addEventListener("click", () => openThemeEditor(holder));
  return edit;
}

function exportButton() {
  const button = document.createElement("button");
  button.className = "button";
  button.textContent = t("Export theme");
  button.addEventListener("click", async () => {
    const path = await invoke("theme_export").catch((error) => {
      toast(t("Could not save:") + " " + String(error), true);
      return null;
    });
    if (path) toast(t("Exported to") + " " + String(path));
  });
  return button;
}

function importButton(holder) {
  const button = document.createElement("button");
  button.className = "button";
  button.textContent = t("Import theme");
  button.addEventListener("click", () => openImport(holder));
  return button;
}

/// A paste box for a theme.json. Nothing is applied until the button is pressed, and a
/// rejected file leaves the box and its text on screen so it can be corrected.
function openImport(holder) {
  const panel = document.createElement("div");
  panel.className = "card-actions";
  panel.style.flexDirection = "column";
  panel.style.alignItems = "stretch";
  panel.style.maxWidth = "420px";

  const box = document.createElement("textarea");
  box.className = "json-box";
  box.rows = 6;
  box.spellcheck = false;
  box.placeholder = t("Paste a theme.json below, or export the current one.");

  const apply = document.createElement("button");
  apply.className = "button";
  apply.textContent = t("Apply JSON");
  apply.addEventListener("click", async () => {
    const imported = await invoke("theme_import", { json: box.value }).catch((error) => {
      toast(t("Could not apply:") + " " + String(error), true);
      return null;
    });
    if (!imported) return;
    toast(t("Imported"));
    showThemeActions(holder);
  });

  const cancel = document.createElement("button");
  cancel.className = "button";
  cancel.textContent = t("Cancel");
  cancel.addEventListener("click", () => showThemeActions(holder));

  const actions = document.createElement("div");
  actions.className = "card-actions";
  actions.append(apply, cancel);

  panel.append(box, actions);
  holder.replaceChildren(panel);
}

// The three schemes the theme editor starts from. Only the base five are named; the four
// derived colours are left to the backend so a preset never inherits the previous theme's.
const PRESETS = {
  Green: { bg: "#1F2020", chrome: "#1F2020", accent: "#00FF00", text: "#E8E8E8", border: "#2E3131", radius: 15 },
  Dark: { bg: "#111315", chrome: "#181B1E", accent: "#8AB4F8", text: "#DADCE0", border: "#2A2F34", radius: 8 },
  Light: { bg: "#F5F6F7", chrome: "#FFFFFF", accent: "#1A73E8", text: "#202124", border: "#D6D9DC", radius: 10 },
};

const DERIVED_COLORS = ["tab", "tab_text", "url_bg", "hover"];

async function openThemeEditor(holder) {
  // A click that silently does nothing reads as a broken button; say the theme could not be read.
  const theme = await invoke("theme_get").then(
    (value) => value,
    (error) => {
      toast(t("Could not open:") + " " + String(error), true);
      return null;
    },
  );
  if (!theme) return;

  const draft = {
    colors: { ...theme.colors },
    radius: theme.radius,
    tab_radius: theme.tab_radius,
    font_size: theme.font_size,
    font_family: theme.font_family,
  };

  // A fresh container per opening: the input listener lives on it, so reopening the editor
  // cannot fire the previous draft's preview over the new one.
  const editor = document.createElement("div");
  const colorInputs = {};
  const numberInputs = {};

  const fields = [
    ["Background", "bg"],
    ["Chrome", "chrome"],
    ["Accent", "accent"],
    ["Text", "text"],
    ["Border", "border"],
    ["Tab", "tab"],
    ["Tab text", "tab_text"],
    ["URL field", "url_bg"],
    ["Hover", "hover"],
  ];

  for (const [label, key] of fields) {
    const input = document.createElement("input");
    input.type = "text";
    input.className = "hex";
    input.value = draft.colors[key] || "";
    input.placeholder = "#RRGGBB";
    colorInputs[key] = input;
    input.addEventListener("input", () => {
      draft.colors[key] = input.value.trim();
    });
    editor.append(row(label, "", input));
  }

  for (const [label, key, min, max] of [
    ["Corner radius", "radius", 0, 20],
    ["Tab radius", "tab_radius", 0, 20],
    ["Font size", "font_size", 11, 20],
  ]) {
    const input = document.createElement("input");
    input.type = "number";
    input.className = "num";
    input.min = String(min);
    input.max = String(max);
    input.value = String(draft[key]);
    numberInputs[key] = input;
    input.addEventListener("input", () => {
      draft[key] = Number(input.value);
    });
    editor.append(row(label, "", input));
  }

  const presets = document.createElement("div");
  presets.className = "card-actions";
  for (const [name, preset] of Object.entries(PRESETS)) {
    const button = document.createElement("button");
    button.className = "button";
    button.textContent = t(name);
    button.addEventListener("click", async () => {
      const { radius: presetRadius, ...colors } = preset;
      // Derived colours are cleared so the backend mixes them from the new base rather
      // than keeping the old scheme's tab and hover shades.
      draft.colors = { ...draft.colors, ...colors };
      for (const key of DERIVED_COLORS) draft.colors[key] = "";
      draft.radius = presetRadius;
      const applied = await preview();
      if (applied && applied.colors) draft.colors = { ...applied.colors };
      paint();
    });
    presets.append(button);
  }
  editor.prepend(presets);

  const paint = () => {
    for (const [key, input] of Object.entries(colorInputs)) input.value = draft.colors[key] || "";
    for (const [key, input] of Object.entries(numberInputs)) input.value = String(draft[key]);
  };

  const close = () => showThemeActions(holder);

  const save = document.createElement("button");
  save.className = "button";
  save.textContent = t("Save");
  save.addEventListener("click", async () => {
    const saved = await invoke("theme_apply", { theme: draft, persist: true }).catch((error) => {
      toast(t("Could not save:") + " " + String(error), true);
      return null;
    });
    // Keep the editor and its draft on screen when the write failed.
    if (!saved) return;
    close();
  });

  const reset = document.createElement("button");
  reset.className = "button";
  reset.textContent = t("Cancel");
  reset.addEventListener("click", async () => {
    // Previews were applied with persist: false, so the theme in memory is the draft;
    // reverting puts the saved baseline back before the editor goes away. A refused revert
    // has to keep the editor open, or Cancel would leave the draft look on screen with no
    // saved theme behind it and no way back.
    const reverted = await invoke("theme_revert").then(
      () => true,
      (error) => {
        toast(t("Could not restore:") + " " + String(error), true);
        return false;
      },
    );
    if (reverted) close();
  });

  const actions = document.createElement("div");
  actions.className = "card-actions";
  actions.append(save, reset);
  editor.append(actions);

  // Dragging a colour fires input many times a second; the first refusal is worth saying,
  // the next fifty are not, so one toast stands until a preview goes through again.
  let previewFailed = false;
  const preview = async () => {
    const next = await invoke("theme_apply", { theme: draft, persist: false }).then(
      (value) => {
        previewFailed = false;
        return value;
      },
      (error) => {
        if (previewFailed) return null;
        previewFailed = true;
        toast(t("Could not apply:") + " " + String(error), true);
        return null;
      },
    );
    return next || null;
  };
  editor.addEventListener("input", () => {
    preview();
  });

  holder.replaceChildren(editor);
}

/** A range input with its value shown next to it. */
export function slider(value, min, max, onCommit) {
  const input = document.createElement("input");
  input.type = "range";
  input.min = String(min);
  input.max = String(max);
  input.value = String(value);
  input.style.width = "220px";
  const shown = document.createElement("span");
  shown.className = "card-note";
  shown.textContent = String(value);
  let committed = value;
  input.addEventListener("input", () => {
    shown.textContent = input.value;
  });
  input.addEventListener("change", async () => {
    const ok = await Promise.resolve()
      .then(() => onCommit(Number(input.value), input))
      .catch(() => false);
    if (ok === false) {
      input.value = String(committed);
      shown.textContent = String(committed);
    } else {
      committed = Number(input.value);
    }
  });
  const holder = document.createElement("div");
  holder.style.display = "flex";
  holder.style.alignItems = "center";
  holder.style.gap = "10px";
  holder.append(input, shown);
  return { input, holder };
}

/** A text field that writes one settings key on change. */
export function textField(invoke, value, key, options = {}) {
  const input = document.createElement("input");
  input.className = "hex";
  input.style.width = options.width || "320px";
  if (options.placeholder) input.placeholder = options.placeholder;
  input.value = value || "";
  let current = String(value || "");
  input.addEventListener("change", async () => {
    const stored = await invoke("settings_set", {
      patch: { [key]: options.number ? Number(input.value) : input.value },
    }).catch(() => undefined);
    if (stored === undefined) input.value = current;
    else current = input.value;
  });
  return input;
}

/** A select over [value, label] pairs that writes one settings key. */
export function selectField(invoke, options, value, key, onAfter) {
  const select = document.createElement("select");
  select.className = "button";
  for (const [optionValue, label] of options) {
    const option = document.createElement("option");
    option.value = String(optionValue);
    option.textContent = typeof label === "function" ? label(optionValue) : t(label);
    if (String(value) === String(optionValue)) option.selected = true;
    select.append(option);
  }
  let current = String(value);
  select.addEventListener("change", async () => {
    const stored = await invoke("settings_set", { patch: { [key]: select.value } }).catch(
      () => undefined,
    );
    if (stored === undefined) {
      select.value = current;
      return;
    }
    current = select.value;
    if (onAfter) onAfter(select.value);
  });
  return select;
}
