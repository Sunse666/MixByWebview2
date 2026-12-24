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
  holder.append(editButton(holder));
  return holder;
}

export function editButton(holder) {
  const edit = document.createElement("button");
  edit.className = "button";
  edit.textContent = t("Edit");
  edit.addEventListener("click", () => openThemeEditor(holder));
  return edit;
}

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

  const fields = [
    ["Background", "bg"],
    ["Chrome", "chrome"],
    ["Accent", "accent"],
    ["Text", "text"],
    ["Border", "border"],
    ["Tab", "tab"],
    ["URL field", "url_bg"],
  ];

  for (const [label, key] of fields) {
    const input = document.createElement("input");
    input.type = "text";
    input.className = "hex";
    input.value = draft.colors[key] || "";
    input.placeholder = "#RRGGBB";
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
    input.addEventListener("input", () => {
      draft[key] = Number(input.value);
    });
    editor.append(row(label, "", input));
  }

  const close = () => holder.replaceChildren(editButton(holder));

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
  editor.addEventListener("input", () => {
    invoke("theme_apply", { theme: draft, persist: false }).then(
      () => {
        previewFailed = false;
      },
      (error) => {
        if (previewFailed) return;
        previewFailed = true;
        toast(t("Could not apply:") + " " + String(error), true);
      },
    );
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
