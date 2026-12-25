// Clearing local data.
import { t } from "../../../i18n.js";
import { row, toggle, switchEl } from "../ui.js";

export function buildClearData({ settings, invoke }) {
  const dataHead = document.createElement("h2");
  dataHead.textContent = t("Clear browsing data");
  dataHead.style.margin = "18px 0 10px";

  const dataCard = document.createElement("div");
  dataCard.className = "card";
  dataCard.style.maxWidth = "720px";

  const KINDS = {
    history: "History",
    bookmarks: "Bookmarks",
    favicons: "Site icons",
    zoom: "Zoom levels",
    session: "Session",
    cookies: "Cookies and site storage",
    cache: "Cache",
  };
  const picked = new Set(["history"]);

  for (const [kind, label] of Object.entries(KINDS)) {
    const box = document.createElement("input");
    box.type = "checkbox";
    box.className = "pick";
    box.checked = picked.has(kind);
    box.addEventListener("change", () => {
      if (box.checked) picked.add(kind);
      else picked.delete(kind);
    });
    const line = document.createElement("div");
    line.className = "entry";
    const text = document.createElement("span");
    text.className = "title";
    text.textContent = t(label);
    line.append(box, text);
    dataCard.append(line);
  }

  const run = document.createElement("button");
  run.className = "button";
  run.textContent = t("Clear selected data");
  const flash = (message) => {
    run.textContent = message;
    setTimeout(() => {
      run.textContent = t("Clear selected data");
    }, 2500);
  };
  run.addEventListener("click", async () => {
    // An empty list would still clear nothing and answer with no kinds, which read as
    // "Cleared: " under the button.
    if (!picked.size) {
      flash(t("Nothing selected"));
      return;
    }
    if (!window.confirm(t("Clear the selected data? This cannot be undone."))) return;
    let message;
    try {
      const done = await invoke("clear_data", { kinds: [...picked] });
      message = t("Cleared") + ": " + (done || []).map((kind) => t(KINDS[kind] || kind)).join(", ");
    } catch (error) {
      message = t("Could not clear:") + " " + String(error);
    }
    flash(message);
  });
  const runRow = document.createElement("div");
  runRow.className = "card-actions";
  runRow.append(run);
  dataCard.append(runRow);

  return [dataHead, dataCard];
}
