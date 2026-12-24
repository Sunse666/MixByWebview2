// New tab page settings.
import { t } from "../../../i18n.js";
import { row, toggle, switchEl } from "../ui.js";

export function buildNewtab({ settings, invoke }) {
  const newtabHead = document.createElement("h2");
  newtabHead.textContent = t("New tab page");
  newtabHead.style.margin = "18px 0 10px";

  const newtabCard = document.createElement("div");
  newtabCard.className = "card";
  newtabCard.style.maxWidth = "720px";

  const toggleRow = (label, value, key, detail = "") => {
    const control = switchEl(value !== false, async (next) => {
      const saved = await invoke("settings_set", { patch: { [key]: next } }).catch(() => undefined);
      return saved !== undefined;
    });
    return row(t(label), detail, control);
  };

  newtabCard.append(
    toggleRow(
      "New tabs open the built-in page",
      settings.new_tab_page,
      "new_tab_page",
      "Turn off to open the start page; a custom address still wins",
    ),
    toggleRow("Show search box", settings.newtab_show_search, "newtab_show_search"),
    toggleRow("Show frequent sites", settings.newtab_show_sites, "newtab_show_sites"),
  );

  const urlInput2 = document.createElement("input");
  urlInput2.className = "hex";
  urlInput2.style.width = "320px";
  urlInput2.placeholder = "https://example.com";
  urlInput2.value = settings.newtab_url || "";
  let currentUrl = urlInput2.value;
  urlInput2.addEventListener("change", async () => {
    const stored = await invoke("settings_set", {
      patch: { newtab_url: urlInput2.value },
    }).catch(() => undefined);
    if (stored === undefined) urlInput2.value = currentUrl;
    else currentUrl = urlInput2.value;
  });
  newtabCard.append(row(t("Custom address"), t("Opens instead of this page"), urlInput2));

  const slider = (label, value, key, min, max) => {
    const input = document.createElement("input");
    input.type = "range";
    input.min = String(min);
    input.max = String(max);
    input.value = String(value);
    input.style.width = "220px";
    const shown = document.createElement("span");
    shown.className = "card-note";
    shown.textContent = String(value);
    let committed = String(value);
    input.addEventListener("input", () => {
      shown.textContent = input.value;
    });
    input.addEventListener("change", async () => {
      const next = Number(input.value);
      const stored = await invoke("settings_set", { patch: { [key]: next } }).catch(
        () => undefined,
      );
      if (stored === undefined) {
        input.value = committed;
        shown.textContent = committed;
      } else {
        committed = String(next);
      }
    });
    const holder = document.createElement("div");
    holder.style.display = "flex";
    holder.style.alignItems = "center";
    holder.style.gap = "10px";
    holder.append(input, shown);
    return row(t(label), "", holder);
  };

  newtabCard.append(
    slider("Max tiles", settings.newtab_tiles ?? 12, "newtab_tiles", 1, 40),
    slider("Max columns", settings.newtab_columns ?? 6, "newtab_columns", 1, 12),
    slider("Tile radius", settings.newtab_radius ?? 50, "newtab_radius", 0, 50),
  );

  return [newtabHead, newtabCard];
}
