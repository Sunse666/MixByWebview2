// Backup export and import.
import { t } from "../../../i18n.js";
import { row, toggle, switchEl } from "../ui.js";

export function buildBackup({ settings, invoke }) {
  const backupHead = document.createElement("h2");
  backupHead.textContent = t("Backup");
  backupHead.style.margin = "18px 0 10px";

  const backupCard = document.createElement("div");
  backupCard.className = "card";
  backupCard.style.maxWidth = "720px";

  const backupNote = document.createElement("span");
  backupNote.className = "card-note";

  const exportButton = document.createElement("button");
  exportButton.className = "button";
  exportButton.textContent = t("Export profile");
  exportButton.addEventListener("click", async () => {
    try {
      const path = await invoke("backup_export");
      backupNote.textContent = String(path);
    } catch (error) {
      backupNote.textContent = t("Could not save:") + " " + String(error);
    }
  });

  const importButton = document.createElement("button");
  importButton.className = "button";
  importButton.textContent = t("Import profile");
  importButton.addEventListener("click", async () => {
    try {
      const count = await invoke("backup_import");
      backupNote.textContent =
        t("Restored") + ": " + t("{n} files").replace("{n}", String(count)) + " — " + t("restart to apply");
    } catch (error) {
      // A failed import used to print "Restored: error: ..." under the buttons, which reads
      // like the profile was replaced.
      backupNote.textContent = t("Could not restore:") + " " + String(error);
    }
  });

  const backupRow = document.createElement("div");
  backupRow.className = "card-actions";
  backupRow.append(exportButton, importButton, backupNote);
  const backupText = document.createElement("div");
  backupText.className = "card-note";
  backupText.textContent = t(
    "Settings, history, bookmarks, theme and icons without the WebView2 profile",
  );
  backupCard.append(backupText, backupRow);

  return [backupHead, backupCard];
}
