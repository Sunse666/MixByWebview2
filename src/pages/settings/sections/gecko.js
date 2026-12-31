// The Gecko view: what it runs on, and where that is.
import { t } from "../../../i18n.js";
import { row } from "../ui.js";

export function buildGecko({ settings, invoke }) {
  const head = document.createElement("h2");
  head.textContent = t("Gecko view");
  head.style.margin = "18px 0 10px";

  const card = document.createElement("div");
  card.className = "card";
  card.style.maxWidth = "720px";

  const note = document.createElement("p");
  note.className = "card-note";
  note.textContent = t(
    "Runs pages in an official Firefox ESR build, so extensions WebView2 cannot load can run. Windows only.",
  );

  // Saved when the field is left, the way the other address fields here are: a path is
  // only right once the reader has finished typing it.
  const folder = document.createElement("input");
  folder.className = "hex";
  folder.style.width = "320px";
  folder.value = settings.gecko_runtime || "";
  let current = folder.value;
  folder.addEventListener("change", async () => {
    const stored = await invoke("settings_set", { patch: { gecko_runtime: folder.value } }).catch(
      () => undefined,
    );
    // The backend normalises what it stores (a pasted path keeps neither spaces nor quotes),
    // so the field shows what came back rather than what was typed.
    if (stored === undefined) folder.value = current;
    else current = folder.value = stored.gecko_runtime || "";
  });

  card.append(
    note,
    row(
      "Firefox ESR folder",
      "Where the runtime the Gecko view embeds is installed; empty looks next to Mix and in MIX_GECKO_RUNTIME",
      folder,
    ),
  );
  return [head, card];
}
