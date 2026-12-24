// Startup: autostart, session restore and the start page.
import { t } from "../../../i18n.js";
import { toast } from "../../feedback.js";
import { row, toggle, switchEl } from "../ui.js";

export function buildStartup({ settings, invoke }) {
  // Autostart is not a setting of ours: it is the login registration the system keeps, so
  // the switch is filled from the plugin instead of from `settings`. It stays disabled
  // until that read answers; a failed read leaves it disabled rather than showing "off"
  // and inviting a click that would just rewrite the registration.
  const autostart = toggle(false, async (value) => {
    const now = await invoke("autostart_set", { enabled: value });
    return now !== undefined;
  });
  autostart.disabled = true;
  invoke("autostart_get").then(
    (enabled) => {
      autostart.setAttribute("aria-checked", String(Boolean(enabled)));
      autostart.disabled = false;
    },
    (error) => {
      toast(t("Could not read:") + " " + String(error), true);
    },
  );

  const restoreRow = row(
    "Restore session",
    "Restore the last session on start",
    toggle(settings.restore_session, async (value) => {
      const saved = await invoke("settings_set", { patch: { restore_session: value } }).catch(
        () => undefined,
      );
      return saved !== undefined;
    }),
  );

  const startHead = document.createElement("h2");
  startHead.textContent = t("Startup");
  startHead.style.margin = "18px 0 10px";
  const startCard = document.createElement("div");
  startCard.className = "card";
  startCard.style.maxWidth = "720px";

  const startUrl = document.createElement("input");
  startUrl.className = "hex";
  startUrl.style.width = "320px";
  startUrl.value = settings.start_url || "";
  let currentStart = startUrl.value;
  startUrl.addEventListener("change", async () => {
    const stored = await invoke("settings_set", { patch: { start_url: startUrl.value } }).catch(
      () => undefined,
    );
    if (stored === undefined) startUrl.value = currentStart;
    else currentStart = startUrl.value;
  });
  const homeUrl = document.createElement("input");
  homeUrl.className = "hex";
  homeUrl.style.width = "320px";
  homeUrl.placeholder = settings.start_url || "https://example.com";
  homeUrl.value = settings.home_url || "";
  let currentHome = homeUrl.value;
  homeUrl.addEventListener("change", async () => {
    const stored = await invoke("settings_set", { patch: { home_url: homeUrl.value } }).catch(
      () => undefined,
    );
    if (stored === undefined) homeUrl.value = currentHome;
    else currentHome = homeUrl.value;
  });
  startCard.append(
    row("Start Mix when the system starts", "", autostart),
    restoreRow,
    row("Start page", "Opened at launch", startUrl),
    row(t("Home address"), t("Opened by the home button; empty uses the start page"), homeUrl),
  );

  return [startHead, startCard];
}
